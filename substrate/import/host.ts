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

    // One live and one imported commons entry reach the study. The private note and the garden do not.
    const shared = await client.request({ type: 'remember_write', kind: 'memory', room: 'house',
        title: 'Foghorn repaired', body: 'The foghorn sounds again.', scope: { scope: 'company' } });
    assert(shared.type === 'remember_write');
    const commons = await client.request({ type: 'recall_query', query: 'foghorn' });
    assert(commons.type === 'recall');
    assert.deepEqual(new Set(commons.hits.map(hit => hit.id)), new Set(['408', shared.id]));

    // Neither commons room opens, even with the House token. Each answers like a room nobody made.
    async function door(room: string) {
        const reply = await fetch(`${url}/room/${room}/spirits`, { redirect: 'error',
            headers: { Authorization: `Bearer ${token}` }, signal: AbortSignal.timeout(5000) });
        await reply.body?.cancel();
        return reply.status;
    }
    const closed = await door('nowhere');
    assert.equal(await door('study'), 200);
    assert(closed >= 400 && closed < 500);

    const importedRoom = scalar('SELECT room FROM memories WHERE id=408');
    const writableRoom = scalar('SELECT room FROM akasha_commons_rooms WHERE writable');
    assert.equal(scalar('SELECT m.id FROM memories m JOIN akasha_commons_rooms c USING (room) WHERE c.writable'), shared.id);
    assert.notEqual(importedRoom, writableRoom);
    assert.equal(await door(importedRoom), closed);
    assert.equal(await door(writableRoom), closed);

    const wake = await client.request({ type: 'continuity', action: 'wake' });
    assert(wake.type === 'continuity' && wake.action === 'wake');
    assert.equal(wake.boat?.id, 411);
    assert.equal(wake.boat.operator, null);
    assert.equal(wake.boat.body, 'Relieve the watch.');
    assert.deepEqual(wake.unboated, [], 'shared writes must not enter a room handoff');

    // Prove each private source is retrievable before checking the same query as a worker.
    const context = async (query: string, familiar?: string) => {
        const reply = await client.request({ type: 'prepare_context', query, familiar, project: 'tidebook', max_bytes: 8192 });
        assert(reply.type === 'context_prepared');
        return reply.text;
    };
    const worker = 'import-reader';
    const tide = await context('tide', worker);
    const light = await context('lighthouse', worker);

    assert.match(await context('tide'), /Check the tide\./);
    assert.match(await context('lighthouse'), /The lighthouse flashes twice/);
    assert.match(tide, /Check the tide before writing/);
    assert.doesNotMatch(light, /Check the tide before writing/);
    for (const text of [tide, light]) {
        assert.match(text, /Use the tidebook/);
        assert.doesNotMatch(text, /The lighthouse flashes twice|Check the tide\./);
    }

    const registry = await client.request({ type: 'commons', action: 'lessons_query',
        family: 'coding', ids: [3003], trigger_only: true });
    assert(registry.type === 'commons' && registry.action === 'lessons_query');
    const lesson = registry.lessons[0];
    assert(lesson);
    assert.equal(lesson.rule, null);
    assert.equal(lesson.authority_state, 'active');
    assert.equal(lesson.superseded_by, null);
    const trigger = lesson.trigger;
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

    await client.request({ type: 'orihon_mode_set', mode: 'log' });
    const replay = await client.request({ type: 'research', action: 'orihon_record', text: 'Replayed text.',
        origin: { harness: 'omp', harness_session_id: 'session-03', source_turn_id: 'session-03:page-03' } });
    assert(replay.type === 'research' && replay.action === 'orihon_record' && replay.replayed && replay.seq === 0);
    assert.equal(scalar("SELECT count(*) FROM orihon_units WHERE room='study'"), '3');

    const previous = BigInt(scalar('SELECT max(id) FROM memories'));
    const write = await client.request({ type: 'remember_write', kind: 'memory',
        title: 'First fresh entry', body: 'Daybreak over the harbour.', scope });
    assert(write.type === 'remember_write' && BigInt(write.id) > previous);
    assert.equal(scalar("SELECT id FROM memories WHERE title='First fresh entry'"), write.id);
    console.log(`Imported Host: Health, RecallQuery, LessonsQuery, Cabinet, Threads, CanonWrite, RememberWrite (${previous} -> ${write.id}) passed`);
} finally {
    client.close();
}
