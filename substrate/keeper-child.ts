// A disposable OMP command runner: real SDK, packaged extension and live Host.
import assert from 'node:assert/strict';
import { AuthStorage } from '@oh-my-pi/pi-coding-agent/session/auth-storage';
import { SessionManager } from '@oh-my-pi/pi-coding-agent/session/session-manager';
import { ModelRegistry } from '@oh-my-pi/pi-coding-agent/config/model-registry';
import { loadExtensions } from '@oh-my-pi/pi-coding-agent/extensibility/extensions/loader';
import { ExtensionRunner } from '@oh-my-pi/pi-coding-agent/extensibility/extensions/runner';

const cwd = process.cwd();
const [entry, generation] = process.argv.slice(2);
const { extensions, runtime, errors } = await loadExtensions([entry], cwd);
assert.deepEqual(errors, []);
const auth = await AuthStorage.create(':memory:');
const registry = new ModelRegistry(auth, undefined, { ignoreLocalModelConfig: true, cacheDbPath: ':memory:' });
const session = SessionManager.inMemory(cwd);
const runner = new ExtensionRunner(extensions, runtime, cwd, session, registry);
await runner.emit({ type: 'session_start' });
const restart = runner.getCommand('athanor-restart');
assert(restart);
const id = process.env.ATHANOR_KEEPER_INSTANCE;
assert(id);

if (await Bun.file(generation).exists()) {
    assert.notEqual(await Bun.file(generation).text(), id);
    console.log('successor registered');
    await Bun.stdin.text();
    await runner.emit({ type: 'session_shutdown' });
    auth.close();
} else {
    await Bun.write(generation, id);
    console.log('first child registered');
    const line = await Bun.stdin.stream().getReader().read();
    assert.equal(new TextDecoder().decode(line.value).trim(), 'restart');
    await restart.handler('', runner.createCommandContext());
}
