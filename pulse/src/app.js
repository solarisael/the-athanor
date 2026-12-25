// @ts-check
import { Panel } from './state.js';
import { connect } from './room.js';
import { count, list, record, roomKey, text } from './protocol.js';
import { status, memories, lines, hallways } from './render.js';

/** @typedef {import('./protocol.js').Reply} Reply */
/** @type {ReturnType<typeof connect> | undefined} */
let active;

/** @param {string} id */
function element(id) {
  const node = document.getElementById(id);

  if (!node) throw new Error(`Missing panel: ${id}`);

  return node;
}

/** @template T @param {string} id @param {(node:HTMLElement, value:T)=>void} show */
function panel(id, show) {
  const node = element(id);

  return new Panel(/** @param {import('./state.js').State<T>} state */ state => {
    status(node, state);
    if (state.phase === 'Live') show(node, state.value);
    controls();
  });
}

/** @param {string} path @param {RequestInit} [options] */
async function read(path, options) {
  const response = await fetch(`/api/${path}`, {
    ...options, cache: 'no-store', redirect: 'error', signal: AbortSignal.timeout(12000),
  });

  if (!response.ok) throw new Error(`Host request failed (${response.status}). Try Refresh.`);

  try {
    return record(await response.json());
  } catch {
    throw new Error('Unreadable Host response.');
  }
}

/** @type {Panel<{mode:string, api:number, schema:number, rooms:number}>} */
const health = panel('facts', (node, value) => {
  node.replaceChildren();
  for (const [key, reading] of Object.entries(value)) {
    const row = document.createElement('div');
    const measurement = document.createElement('b');
    measurement.textContent = String(reading);
    row.append(key, measurement);
    node.append(row);
  }
});

/** @type {Panel<string[]>} */
const layout = panel('rooms', (node, rooms) => {
  node.textContent = rooms.length ? '' : 'No rooms configured.';
  for (const room of rooms) {
    const button = document.createElement('button');
    button.textContent = room;
    button.setAttribute('aria-pressed', String(active?.room === room));
    button.onclick = () => selectRoom(room);
    node.append(button);
  }
});

/** @type {Panel<string[]>} */
const spirits = panel('spirits', (node, rooms) => {
  node.textContent = rooms.join(' · ') || 'No active rooms.';
  element('targets').replaceChildren(...rooms.map(room => new Option(room, room)));
});

/** @type {Panel<number>} */
const insula = panel('insula', (node, transitions) => {
  node.textContent = `${transitions.toLocaleString()} transitions`;
});

/** @type {Panel<{instances:string[], recipient:string|null}>} */
const sessions = panel('sessions', (node, { instances, recipient }) => {
  node.textContent = instances.length ? '' : 'No attached sessions.';
  for (const id of instances) {
    const row = document.createElement('p');
    row.textContent = id === recipient ? `Chat recipient · ${id}` : id;
    node.append(row);
  }
});

const chat = panel('lines', lines);
const receipts = panel('activity', hallways);

function refresh() {
  health.load(async () => {
    const data = await read('health');

    if (data.type !== 'health' || (data.mode !== 'postgres' && data.mode !== 'vault')) {
      throw new Error('Unknown House mode.');
    }

    return { mode: data.mode, api: count(data.host_api), schema: count(data.schema_version), rooms: count(data.rooms) };
  });
  layout.load(async () => list((await read('layout')).rooms, roomKey));
  if (active) inspect(active.room);
}

/** @param {string} room */
function inspect(room) {
  const prefix = `room/${room}/`;
  element('targets').replaceChildren();
  spirits.load(async () => {
    const data = await read(prefix + 'spirits');

    if (data.type !== 'spirits') throw new Error('Invalid spirit roster.');

    return list(data.rooms, roomKey);
  });
  insula.load(async () => {
    const data = await read(prefix + 'insula/status');

    if (data.type !== 'insula') throw new Error('Invalid Insula status.');

    return count(data.transitions);
  });
  sessions.load(async () => {
    const data = await read(prefix + 'session', {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ action: 'status' }),
    });

    if (data.action !== 'status') throw new Error('Invalid session status.');

    return { instances: list(data.instances, text), recipient: data.chat_recipient === null ? null : text(data.chat_recipient) };
  });
}

/** @param {string} room */
function selectRoom(room) {
  if (active?.room === room) return;
  if (active && [...document.querySelectorAll('textarea')].some(field => field.value) &&
      !confirm('Discard unsent messages and change rooms?')) return;

  active?.close();
  for (const { form, outcome } of actions) {
    form.reset();
    outcome.set({ phase: 'Idle' });
  }
  for (const button of element('rooms').querySelectorAll('button')) {
    button.setAttribute('aria-pressed', String(button.textContent === room));
  }

  element('welcome').hidden = true;
  for (const id of ['workspace', 'monitor', 'roster']) element(id).hidden = false;
  element('title').textContent = room;
  element('title').focus();
  active = connect(room, { chat, receipts });
  inspect(room);
}

/** @param {FormData} fields @param {string} key */
function field(fields, key) {
  const input = text(fields.get(key)).trim();

  if (!input) throw new Error('Enter text before submitting.');

  return input;
}

/** @param {string} id @param {string} result
 * @param {(data:FormData)=>Exclude<import('./protocol.js').Command, {type:'subscribe'}>} command
 */
function action(id, result, command) {
  const form = element(id);
  const button = form.querySelector('button');

  if (!(form instanceof HTMLFormElement) || !button) throw new Error(`Invalid form: ${id}`);

  /** @type {Panel<Reply>} */
  const outcome = panel(result, (node, response) => {
    switch (response.type) {
      case 'recall': memories(node, response.hits); return;
      case 'chat_say': node.textContent = `Message ${response.phase} · ${response.turn_id}`; break;
      case 'hallway_post': node.textContent = `Posted · Message ${response.sequence}`; break;
      case 'hallway_knock_create': node.textContent = `Knock created · ${response.knock_id}`; break;
    }
  });

  form.onsubmit = async event => {
    event.preventDefault();
    const connection = active;

    if (!connection || button.disabled) return;

    const data = new FormData(form);
    await outcome.load(() => connection.request(command(data)));

    if (connection !== active || id === 'recall') return;

    const draft = form.querySelector('textarea');

    if (outcome.state.phase === 'Live' && draft && draft.value === data.get(draft.name)) draft.value = '';
    inspect(connection.room);
  };

  return { form, button, outcome };
}

const actions = [
  action('say', 'sent', data => ({ type: 'chat_say', turn_id: crypto.randomUUID(), text: field(data, 'message') })),
  action('recall', 'hits', data => ({ type: 'recall_query', query: field(data, 'query') })),
  action('post', 'posted', data => ({ type: 'hallway_post', hallway: field(data, 'hallway'), body: field(data, 'body') })),
  action('knock', 'knocked', data => ({
    type: 'hallway_knock_create', target_room: roomKey(field(data, 'target')), prompt: field(data, 'prompt'), ttl_secs: 300,
  })),
];

function controls() {
  const house = health.state;
  const signal = element('health');
  status(signal, house);
  if (house.phase === 'Live') signal.textContent = `Online · ${house.value.mode}`;

  const stream = element('connection');
  const failure = [chat.state, receipts.state].find(state => state.phase === 'Failed');
  const ready = active?.ready() ?? false;
  stream.dataset.phase = failure ? 'Failed' : ready ? 'Live' : 'Loading';
  stream.textContent = failure?.reason ?? (ready ? 'Live' : 'Connecting…');

  const session = sessions.state;
  const recipient = session.phase === 'Live' && session.value.recipient;
  element('recipient').textContent = recipient ? 'Chat recipient attached.' : 'No confirmed chat recipient. Refresh to check.';
  const postgres = house.phase === 'Live' && house.value.mode === 'postgres';
  element('availability').textContent = postgres ? '' : 'Posting and knocking require a Postgres House.';

  for (const { form, button, outcome } of actions) {
    const allowed = form.id === 'say' ? recipient : form.id === 'recall' || postgres;
    button.disabled = !ready || !allowed || outcome.state.phase === 'Loading';
  }
}

const views = element('views').querySelectorAll('button');
for (const button of views) {
  button.onclick = () => {
    for (const view of views) {
      view.setAttribute('aria-pressed', String(view === button));
      element(text(view.getAttribute('aria-controls'))).hidden = view !== button;
    }
  };
}

element('refresh').onclick = refresh;
refresh();
