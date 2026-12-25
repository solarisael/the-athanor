import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { HostClient } from '../../adapters/core/src/client.ts';

const { SANDBOX_URL: url, SANDBOX_TOKEN: token, SANDBOX_PG_URL: db } = process.env;

if (!url || !token || !db || process.env.SANDBOX_MODE !== 'postgres') {
    throw new Error('run via substrate/verify_import.sh');
}

function scalar(statement: string) {
    return execFileSync('psql', ['-XqAt', '-v', 'ON_ERROR_STOP=1', String(db), '-c', statement],
        { encoding: 'utf8' }).trim();
}

const health = await fetch(`${url}/health`, { redirect: 'error', signal: AbortSignal.timeout(5000) });
assert.equal(health.status, 200);
assert.equal((await health.json() as { mode: string }).mode, 'postgres');
const client = new HostClient({ url, token, room: 'study', operator: 'reader' });
const scope = { scope: 'private' } as const;

try {
    const recall = await client.request({ type: 'recall_query', query: 'lighthouse' });
    assert(recall.type === 'recall' && recall.hits.some(hit => hit.id === '401'));

    const registry = await client.request({ type: 'commons', action: 'lessons_query',
        family: 'coding', ids: [3003], trigger_only: true });
    assert(registry.type === 'commons' && registry.action === 'lessons_query');
    const trigger = registry.lessons[0]?.trigger;
    assert.deepEqual(trigger?.language_keys, ['typescript', 'tsx', 'wgsl', 'powershell', 'nix']);
    assert.deepEqual(trigger?.trigger_scope, [
        { named_tool_path: { tool: 'edit', glob: '**/*.{ts,tsx,wgsl}' } },
        { named_tool: 'familiar_dispatch' }, { named_tool: 'edit' },
        { named_tool: 'write' }, { named_tool: 'read' },
    ]);

    const cabinet = await client.request({ type: 'continuity', action: 'anamnesis_read',
        mode: 'consult', query: 'fog watch' });
    assert(cabinet.type === 'continuity' && cabinet.action === 'anamnesis_read');
    assert.deepEqual(new Map(cabinet.entries.map(entry => [entry.id, entry.owner])),
        new Map([[8001, 'study'], [8002, 'house']]));

    // 406 left this thread before the import. It rejoins under a new ID, never the departed one.
    const joined = await client.request({ type: 'continuity', action: 'thread_memories',
        thread: 'Lights & fog', memory_ids: [406] });
    assert(joined.type === 'continuity' && joined.action === 'thread_memories');
    assert.equal(joined.memories[0]?.already_member, false);
    assert.equal(scalar('SELECT id FROM memory_thread_members WHERE thread_id=8101 AND memory_id=406'), '9000');
    const canon = await client.request({ type: 'canon_write', owner: 'study', name: 'Signal tower',
        entity_type: 'place', summary: 'After the import', scope });
    assert(canon.type === 'canon_write');
    assert.equal(scalar("SELECT id FROM named_entities WHERE owner='study' AND term_key='Signal tower'"), String(canon.id));

    const previous = BigInt(scalar('SELECT max(id) FROM memories'));
    const write = await client.request({ type: 'remember_write', kind: 'memory',
        title: 'First fresh entry', body: 'Daybreak over the harbour.', scope });
    assert(write.type === 'remember_write' && BigInt(write.id) > previous);
    assert.equal(scalar("SELECT id FROM memories WHERE title='First fresh entry'"), write.id);
    console.log(`Imported Host: Health, RecallQuery, LessonsQuery, Cabinet, Threads, CanonWrite, RememberWrite (${previous} -> ${write.id}) passed`);
} finally {
    client.close();
}
