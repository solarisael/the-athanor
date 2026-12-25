// Optional OMP companion for `athanor keeper`. This dedicated slot never owns chat.
import type { ExtensionAPI } from '@oh-my-pi/pi-coding-agent/extensibility/extensions/types';
import { HostClient } from '../adapters/core/src/client.ts';
import { resolveEnv } from '../adapters/core/src/env.ts';
import { uuid } from '../adapters/core/src/inputs.ts';

export default function keeperSession(pi: ExtensionAPI) {
    const instance_id = uuid.parse(process.env.ATHANOR_KEEPER_INSTANCE);
    const client = new HostClient(resolveEnv(), { timeoutMs: 4000 });
    let state: 'starting' | 'ready' | 'arming' | 'closed' = 'starting';
    let timer: ReturnType<typeof setInterval>;

    pi.on('session_start', async (_, ctx) => {
        if (state !== 'starting') return;

        const registration = await client.session({ action: 'attach', instance_id, chat_recipient: false });

        if (registration.action !== 'attached') throw new Error('Keeper registration failed');

        state = 'ready';
        timer = setInterval(async () => {
            try {
                await client.session({ action: 'heartbeat', instance_id });
            } catch {
                clearInterval(timer);
                state = 'closed';
                ctx.ui.notify('Keeper lease lost. Restart this session manually.', 'warning');
            }
        }, registration.lease_secs * 1000 / 3);
        timer.unref();
    });

    pi.registerCommand('athanor-restart', {
        description: 'Relaunch this idle OMP process with its original keeper command line',
        async handler(_, ctx) {
            if (state !== 'ready' || !ctx.isIdle() || ctx.hasPendingMessages()) {
                throw new Error('Restart requires a live keeper lease and an idle session');
            }

            state = 'arming';
            const session = ctx.sessionManager.getSessionId();
            const ack = await client.session({ action: 'control', instance_id, control: { kind: 'restart' } });

            // Never retry an ambiguous enqueue. An exit code without this exact
            // lease and one queued control cannot authorize a replacement.
            if (ack.action !== 'control_queued' || state !== 'arming' || !ctx.isIdle() ||
                ctx.hasPendingMessages() || session !== ctx.sessionManager.getSessionId()) {
                throw new Error('Session changed while arming restart; refusing to exit');
            }

            clearInterval(timer);
            client.close();
            // OMP's normal shutdown always exits zero. Return from the command
            // before handing the reserved keeper status back to the supervisor.
            setTimeout(() => process.exit(87), 0);
        },
    });

    pi.on('session_shutdown', async () => {
        clearInterval(timer);
        state = 'closed';
        try {
            await client.session({ action: 'detach', instance_id });
        } finally {
            client.close();
        }
    });
}
