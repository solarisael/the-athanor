// Run only through verify_host.sh: every write belongs to a fresh sandbox.
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';

const mode = process.argv[2];
const { SANDBOX_URL: url, SANDBOX_TOKEN: token, SANDBOX_DIR: dir,
    SANDBOX_PG_URL: database, SANDBOX_NATS_URL: nats } = process.env;
assert(['postgres', 'vault'].includes(mode));
assert(/^http:\/\/127\.0\.0\.1:\d+$/.test(url) && token && dir, 'missing isolated sandbox');

const auth = { authorization: `Bearer ${token}` };
const upgrade = {
    connection: 'Upgrade', upgrade: 'websocket', 'sec-websocket-version': '13',
    'sec-websocket-key': 'dGhlIHNhbXBsZSBub25jZQ==',
};
const secrets = [token, 'wrong-bearer-proof', database, nats];
const sockets = new Set();
const query = 'copperthrush';
const recall = { type: 'recall_query', query };
const note = { type: 'remember_write', kind: 'memory', scope: { scope: 'private' },
    title: 'Beacon log', body: 'A copperthrush nested by the lantern.' };

function decode(text) {
    for (const secret of secrets) {
        assert(!secret || !text.includes(secret), 'Host leaked credentials');
    }

    return JSON.parse(text);
}

function failure(body, classes) {
    assert(classes.includes(body.class), `expected ${classes}, got ${body.class} (${body.code})`);
    assert.equal(body.retryable, false);
    assert.match(body.code, /\S/);
    assert.match(body.message, /\S/);
    assert.match(body.hop.layer, /\S/);
    assert.match(body.hop.file, /\S/);
    assert(body.hop.line > 0);
}

async function http(path, status = 200, headers = auth, request) {
    const options = { headers, signal: AbortSignal.timeout(5000), redirect: 'error' };

    if (request !== undefined) {
        options.method = 'POST';
        options.headers = { ...headers, 'content-type': 'application/json' };
        options.body = JSON.stringify(request);
    }

    const response = await fetch(url + path, options);
    assert.equal(response.status, status, `${path.split('?')[0]}: HTTP ${response.status}, expected ${status}`);
    assert.match(response.headers.get('content-type'), /^application\/json/);

    return decode(await response.text());
}

async function rooms() {
    const response = await http('/room/study/spirits');
    assert.equal(response.type, 'spirits');

    return response.rooms.sort();
}

async function reception() {
    const health = await http('/health', 200, {});
    assert.equal(health.type, 'health');
    assert.equal(health.mode, mode);
    assert.equal(health.host_api, 3);
    assert.equal(health.schema_version, 1);
    assert.equal(health.rooms, 2);
    assert.deepEqual(await rooms(), ['garden', 'study']);

    // A failed WebSocket client hides the HTTP status and body. Send the actual upgrade headers.
    const queryToken = `?token=${encodeURIComponent(token)}`;
    for (const [path, headers, body] of [
        ['spirits', {}], ['insula/status', {}], ['session', {}, { action: 'status' }],
        ['spirits', { authorization: 'Bearer wrong-bearer-proof' }],
        ['spirits' + queryToken, {}], ['ws', upgrade], ['ws' + queryToken, upgrade],
        ['ws' + queryToken, { ...upgrade, ...auth }],
        ['ws', { ...upgrade, ...auth, 'sec-websocket-protocol': token }],
    ]) {
        failure(await http('/room/study/' + path, 401, headers, body), ['unauthorized']);
    }
}

async function proofReceipts() {
    const record = '/v1/proof/record';
    const status = '/v1/proof/status';
    const lookup = '/v1/proof/query';
    const target = {
        repo_key: 'sandbox/project', git_tree_sha: 'b'.repeat(40), base_commit_sha: 'c'.repeat(40),
    };
    const green = {
        ...target, proof_kind: 'tests', verdict: 'pass', command: 'cargo test', surface: 'rust',
        exit_code: 0, artifact_paths: ['target/report.txt'], base_tree_sha: 'a'.repeat(40),
    };

    for (const path of [record, status, lookup]) {
        failure(await http(path, 401, {}, {}), ['unauthorized']);
    }
    failure(await http(record, 400, auth, { ...green, red_to_green: true }), ['invalid_input']);
    failure(await http(record, 400, auth, { ...green, exit_code: 2 }), ['invalid_input']);
    failure(await http(lookup, 400, auth, { ...target, git_tree_sha: 'HEAD' }), ['invalid_input']);
    assert.deepEqual(await http(status, 200, auth, target), []);

    const red = await http(record, 200, auth, {
        ...green, git_tree_sha: green.base_tree_sha, verdict: 'fail', exit_code: 1,
    });
    assert.equal(red.red_to_green, false);
    const receipt = await http(record, 200, auth, green);
    assert(Number.isFinite(Date.parse(receipt.recorded_at)));
    assert.deepEqual(receipt, { ...green, red_to_green: true, recorded_at: receipt.recorded_at });

    for (const field of [{ command: 'cargo\0test' }, { surface: 'a\0b' }, { artifact_paths: ['a\0b'] },
        { repo_key: 'a\0b' }, { repo_key: 'a'.repeat(2049) }, { proof_kind: 'b'.repeat(129) }]) {
        failure(await http(record, 400, auth, { ...green, verdict: 'fail', ...field }), ['invalid_input']);
    }

    assert.deepEqual(await http(status, 200, auth, target), [receipt]);
    assert.deepEqual(await http(lookup, 200, auth, { ...target, base_commit_sha: null }), [receipt]);
    assert.deepEqual(await http(lookup, 200, auth, { ...target, base_commit_sha: 'd'.repeat(40) }), []);
    assert.deepEqual(await http(status, 200, auth, { ...target, git_tree_sha: 'e'.repeat(40) }), []);
}

async function bounded(promise, label) {
    let timer;
    const deadline = new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error(`${label} timed out`)), 5000);
    });

    try {
        return await Promise.race([promise, deadline]);
    } finally {
        clearTimeout(timer);
    }
}

async function connect(room) {
    const ws = new WebSocket(`${url.replace('http:', 'ws:')}/room/${room}/ws`, { headers: auth });
    sockets.add(ws);
    const closed = new Promise(resolve => {
        ws.onclose = () => { sockets.delete(ws); resolve(); };
    });
    // Preserve wire order, including frames received before the next assertion runs.
    const reader = new ReadableStream({
        start(controller) {
            ws.onmessage = ({ data }) => controller.enqueue(data);
            closed.then(() => controller.close());
        },
    }).getReader();
    const opened = new Promise((resolve, reject) => {
        ws.onopen = resolve;
        ws.onerror = () => reject(new Error(`${room} upgrade failed`));
    });
    await bounded(opened, `${room} upgrade`);

    async function next(label) {
        const frame = await bounded(reader.read(), `${room} ${label}`);
        assert(!frame.done, `${room} closed before ${label}`);
        const envelope = decode(frame.value);
        assert.equal(envelope.version, 1);

        return envelope;
    }

    async function exchange(command, overrides) {
        const meta = { room, request_id: randomUUID(), correlation_id: randomUUID(), ...overrides };
        ws.send(JSON.stringify({ version: 1, meta, command }));
        const reply = await next(command.type);
        assert.equal(reply.request_id, meta.request_id, `${command.type}: unmatched or out-of-order reply`);
        assert.equal(reply.correlation_id, meta.correlation_id);

        return reply.body;
    }

    async function call(command, expected = command.type) {
        const body = await exchange(command);
        assert.equal(body.kind, 'response', `${command.type}: ${body.class} (${body.code})`);
        assert.equal(body.type, expected);

        return body;
    }

    async function refuse(command, classes, overrides) {
        const body = await exchange(command, overrides);
        assert.equal(body.kind, 'error', `${command.type} was not refused`);
        failure(body, classes);
    }

    return { call, refuse, next, closed };
}

async function memory(study) {
    await study.refuse(note, ['forbidden'], { room: 'garden' });
    await study.refuse(note, ['forbidden'], { operator: 'stranger' });
    assert.deepEqual((await study.call(recall, 'recall')).hits, []);

    const subscriber = await connect('study');
    const topic = 'recall';
    const first = await subscriber.call({ type: 'subscribe', topic }, 'subscribed');
    assert.equal(first.topic, topic);
    assert(Number.isSafeInteger(first.sequence) && first.sequence > 0);
    assert.deepEqual(first.snapshot.at(-1), { type: 'recall_delta', hits: [] });

    const { id } = await study.call(note);
    assert.match(id, /\S/);
    const { hits } = await study.call(recall, 'recall');
    assert.match(hits[0].excerpt, /copperthrush/i);
    const delta = await subscriber.next('recall delta');
    assert.equal(delta.body.kind, 'event');
    assert.equal(delta.body.meta.projection_id, topic);
    assert.equal(delta.body.meta.sequence, first.sequence + 1);
    assert.match(delta.body.meta.state_hash, /^[0-9a-f]{64}$/);
    assert.deepEqual(delta.body.event, { type: 'recall_delta', hits });
    assert.equal((await subscriber.call({ type: 'unsubscribe', topic }, 'unsubscribed')).topic, topic);

    const { text } = await study.call({ type: 'prepare_context', query, max_bytes: 2048 }, 'context_prepared');
    assert(Buffer.byteLength(text) <= 2048);
    assert.match(text, /copperthrush/i);

    return id;
}

async function embeddings(study, id) {
    const log = Bun.file(`${dir}/embed-log`);
    if (mode === 'vault') {
        assert.equal(await log.exists(), false, 'Vault contacted the embedding endpoint');
        return;
    }
    assert.equal(sql(`SELECT model FROM akasha_embeddings WHERE memory_id=${BigInt(id)}`), 'sandbox:fixture');
    const semantic = { ...recall, query: 'zephyrquartz' };
    assert.equal((await study.call(semantic, 'recall')).hits[0]?.id, id);
    const prepared = await study.call({ type: 'prepare_context', query: semantic.query, max_bytes: 2048 }, 'context_prepared');
    assert.match(prepared.text, /copperthrush/i);
    const saved = await study.call({ ...note, title: 'Pier', body: 'wharfplank' });
    const fallback = await study.call({ ...recall, query: 'wharfplank' }, 'recall');
    assert.equal(fallback.hits[0]?.id, saved.id);
    const requests = await log.text();
    assert.match(requests, /passage:offline/);
    assert.match(requests, /query:offline/);
    console.log('Host embeddings: semantic Recall, context, durable write and HTTP 500 fallback passed');
}

async function portable(study) {
    const instance_id = randomUUID();
    const post = (request, status) => http('/room/study/session', status, auth, request);
    const attach = { action: 'attach', instance_id, chat_recipient: true };
    assert.deepEqual(await post(attach), { action: 'attached', instance_id, lease_secs: 30 });
    assert.deepEqual(await post({ action: 'heartbeat', instance_id }), { action: 'heartbeat', instance_id, lease_secs: 30 });
    failure(await post({ ...attach, instance_id: randomUUID() }, 409), ['conflict']);
    assert.equal((await post({ action: 'status' })).chat_recipient, instance_id);

    const message = { turn_id: randomUUID(), text: 'Signal the garden.' };
    const say = await study.call({ type: 'chat_say', ...message });
    assert.equal(say.turn_id, message.turn_id);
    assert.equal(say.phase, 'settled');

    const delivery = { action: 'chat_delivery', instance_id };
    assert.deepEqual(await post(delivery), { action: 'chat_delivery', messages: [message], controls: [] });
    assert.deepEqual((await post(delivery)).messages, []);
    assert.deepEqual(await post({ action: 'detach', instance_id }), { action: 'detached', instance_id });
    assert.deepEqual(await post({ action: 'status' }), { action: 'status', chat_recipient: null, instances: [] });
}

async function worker(study) {
    const instance_id = randomUUID();
    const step = event => ({ type: 'worker_step', instance_id, event });
    assert.equal((await study.call(step('bind_session'))).phase, 'starting');
    await study.refuse(step('settle'), ['illegal_transition']);
    assert.equal((await study.call(step('begin_work'))).phase, 'working');
    assert.equal((await study.call(step('settle'))).phase, 'settled');
}

function sql(input) {
    const run = Bun.spawnSync(['psql', '-XqAtw', '-v', 'ON_ERROR_STOP=1', database], {
        stdin: Buffer.from(input), stdout: 'pipe', stderr: 'inherit', timeout: 5000,
    });
    assert.equal(run.exitCode, 0, 'sandbox psql failed');

    return run.stdout.toString().trim();
}

function seedPlanes() {
    // Only the GIGA review is under test. Settle its evidence in one transaction so
    // the classifier never races this seed, and all settlement guards stay active.
    const result = sql(`
        BEGIN;
        INSERT INTO hallway_channels(hallway) VALUES ('lantern');
        INSERT INTO hallway_members(hallway,room) VALUES ('lantern','study'), ('lantern','garden');
        INSERT INTO hallway_knock_admission(from_room,to_room) VALUES ('study','garden');
        INSERT INTO docket_goals(slug,title,owner_room,status)
            VALUES ('shore','Survey the shore','study','active') RETURNING goal_id;
        INSERT INTO spells(spell_id,scope,definition) VALUES ('survey','study','{
            "id":"survey","version":"1.0.0","class":"map-reduce","purpose":"Survey",
            "roles":{"finder":{"tier":"swarm-cheap","tools":["read"],"promptFile":"finder.md"}},
            "proofCheckers":["file-quote"],"bounceCap":3
        }');
        INSERT INTO giga_events(room,source_kind,capture_session,capture_key,payload)
        VALUES ('study','conversation_window','tour','walk',jsonb_build_array(jsonb_build_object(
            'id','turn-a','role','user','text','Blue sails','sha256',encode(digest('Blue sails','sha256'),'hex'))));
        UPDATE giga_events SET queue_state='leased', attempts=1, lease_nonce=gen_random_uuid(),
            lease_until=now()+interval '1 minute' WHERE capture_session='tour';
        UPDATE giga_events SET queue_state='done', lease_nonce=NULL, lease_until=NULL WHERE capture_session='tour';
        INSERT INTO giga_candidates(room,event_id,summary,proof_ids)
            SELECT room,event_id,'Blue sails',ARRAY['turn-a'] FROM giga_events WHERE capture_session='tour'
            RETURNING candidate_id;
        COMMIT;
        SELECT encode(digest,'hex') FROM restart_capabilities WHERE principal='study' AND operation='request';
    `);
    const [goal, candidate, capability] = result.split('\n');
    assert(/^[a-f0-9]{64}$/.test(capability), 'missing sandbox restart grant');
    secrets.push(capability);

    return { goal_id: Number(goal), candidate_id: Number(candidate), capability };
}

const post = { type: 'hallway_post', hallway: 'lantern', body: 'Light the beacon.' };
const knock = { type: 'hallway_knock_create', target_room: 'garden', prompt: 'Report visibility.', ttl_secs: 60 };
const quest = { type: 'docket', action: 'post_quest', title: 'Chart the coast', slug: 'chart' };
const restart = { type: 'restart', action: 'request', reason: 'Exercise the keeper.' };
const review = { type: 'giga_review', event: 'park_curio' };
const cast = { cast_id: randomUUID(), spell_id: 'survey', honesty: 'primary', phase: 'delivered',
    bounces: 0, target_digest: 'a'.repeat(64) };
const evidence = { manifest_targets: 2, covered: 2, not_covered: 0, findings: 0, bad_quotes: 0,
    verifier: { status: 'passed', findings_sampled: 0, clean_sampled: 1 } };
const retire = { type: 'spirit_step', event: 'retire' };

async function planes(study, garden, memoryId) {
    const { goal_id, candidate_id, capability } = seedPlanes();
    const amend = await study.call({ type: 'amend_memory', target_id: Number(memoryId), changed: 'South lantern.' });
    assert(amend.id > 0);
    assert.equal(sql("SELECT memory_id FROM memory_amendments WHERE changed='South lantern.'"), memoryId);
    const canon = await study.call({ type: 'canon_write', owner: 'study', name: 'South tower',
        entity_type: 'place', summary: 'The old beacon.', scope: note.scope });
    assert.equal(String(canon.id), sql("SELECT id FROM named_entities WHERE owner='study' AND summary='The old beacon.'"));

    const message = await study.call(post);
    assert.equal(String(message.sequence), sql("SELECT sequence FROM hallway_messages WHERE from_room='study' AND body='Light the beacon.'"));
    const { knock_id } = await study.call(knock);
    for (const [event, status] of [['claim', 'claimed'], ['settle_started', 'started'], ['settle_completed', 'completed']]) {
        const step = await garden.call({ type: 'hallway_knock_step', knock_id, event });
        assert.equal(step.knock_id, knock_id);
        assert.equal(step.status, status);
    }

    const docket = await study.call({ ...quest, goal_id });
    assert.equal(String(docket.quest_id), sql("SELECT quest_id FROM docket_quests WHERE slug='chart'"));
    await study.refuse({ ...restart, capability_digest: '0'.repeat(64) }, ['not_permitted']);
    const intent = await study.call({ ...restart, capability_digest: capability });
    assert.equal(intent.state, 'requested');
    assert.equal(intent.intent_id, sql("SELECT intent_id FROM restart_intents WHERE room='study' AND state='requested'"));
    const curio = await study.call({ ...review, candidate_id });
    assert.equal(curio.candidate_id, candidate_id);
    assert.equal(curio.state, 'curio');
    assert.equal(sql("SELECT review_state FROM giga_candidates WHERE room='study'"), 'curio');

    await study.refuse({ type: 'spell_cast_record', ...cast }, ['precondition_failed']);
    const receipt = await study.call({ type: 'spell_cast_evidence', cast, evidence }, 'spell_cast_record');
    assert.equal(receipt.cast_id, cast.cast_id);
    assert.equal(receipt.phase, 'delivered');
    assert.equal(sql("SELECT cast_id FROM spell_casts WHERE room='study' AND phase='delivered'"), cast.cast_id);
    assert.equal(sql("SELECT count(*) FROM insula_transitions WHERE machine='worker_instance' AND to_state='settled'"), '1');
}

async function dynamicRoom(study) {
    failure(await http('/room/attic/spirits', 404), ['not_found']);
    sql(`BEGIN;
        INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('attic','Attic','reader');
        NOTIFY athanor_spirits, 'attic';
        COMMIT;`);

    // NOTIFY is asynchronous. Bound propagation, then require the very first upgrade to succeed.
    const deadline = performance.now() + 5000;
    while (!(await rooms()).includes('attic')) {
        assert(performance.now() < deadline, 'Host did not open attic after NOTIFY');
        await Bun.sleep(25);
    }

    const attic = await connect('attic');
    const retired = await attic.call({ ...retire, target_room: 'attic' });
    assert.equal(retired.room, 'attic');
    assert.equal(retired.state, 'retired');
    await bounded(attic.closed, 'attic retirement');
    failure(await http('/room/attic/ws', 404, { ...auth, ...upgrade }), ['not_found']);
    failure(await http('/room/attic/spirits', 404), ['not_found']);
    assert.deepEqual(await rooms(), ['garden', 'study']);
    assert.match((await study.call(recall, 'recall')).hits[0].excerpt, /copperthrush/i);
}

async function vault(study, garden, id) {
    assert.match(id, /^[a-f0-9-]+\.md$/);
    const saved = await Bun.file(`${dir}/vault/study/${id}`).text();
    assert(saved.includes(note.body));
    assert.deepEqual((await garden.call(recall, 'recall')).hits, []);
    const { hits } = await study.call({ ...recall, query: 'lighthouse' }, 'recall');
    assert(hits.some(hit => hit.score > 0 && /guides boats/.test(hit.excerpt)));
    assert(hits.some(hit => hit.score > 0 && /Lighthouse log/i.test(hit.title + hit.excerpt)));

    for (const command of [post, knock, { type: 'hallway_knock_step', knock_id: randomUUID(), event: 'claim' },
        { ...quest, goal_id: 1 }, { ...restart, capability_digest: '0'.repeat(64) }, { ...review, candidate_id: 1 },
        { type: 'spell_cast_record', ...cast }, { type: 'spell_cast_evidence', cast, evidence },
        { ...retire, target_room: 'study' }]) {
        await study.refuse(command, ['configuration', 'not_permitted']);
    }

    assert.deepEqual(await rooms(), ['garden', 'study']);
}

if (mode === 'postgres') {
    assert(/^postgresql:\/\/postgres@localhost:55432\/postgres\?host=\/tmp\/athanor-socket\.[a-zA-Z0-9]{8}$/.test(database));
    assert(nats && new URL(nats).hostname === '127.0.0.1');
    secrets.push(new URL(nats).password);
    assert.equal(sql('SHOW data_directory'), `${dir}/pg`);
} else {
    assert(!database && !nats && !process.env.DATABASE_URL && !process.env.NATS_URL);
}

try {
    await reception();
    await proofReceipts();
    const study = await connect('study');
    const garden = await connect('garden');
    const id = await memory(study);
    await embeddings(study, id);
    await portable(study);
    await worker(study);
    const insula = await http('/room/study/insula/status');
    assert.equal(insula.type, 'insula');
    assert(insula.transitions > 0);
    assert.equal((await study.call({ type: 'orihon_mode_set', mode: 'fold' })).mode, 'fold');

    if (mode === 'postgres') {
        await planes(study, garden, id);
        await dynamicRoom(study);
    } else {
        await vault(study, garden, id);
    }
} finally {
    for (const socket of sockets) socket.close();
}
