// @ts-check
import { advance } from './state.js';
import { count, record, reply, roomKey, text, topicKey, update } from './protocol.js';

/**
 * @typedef {import('./protocol.js').Command} Command
 * @typedef {import('./protocol.js').Reply} Reply
 * @typedef {import('./protocol.js').Topic} Topic
 * @typedef {import('./state.js').Panel<import('./state.js').Projection>} Stream
 * @typedef {{command:Command, resolve:(response:Reply)=>void, reject:(error:Error)=>void,
 *           timer:ReturnType<typeof setTimeout>}} Pending
 */

/** @type {Topic[]} */
const topics = ['chat', 'receipts'];

/** One socket lifetime per room selection. Only subscriptions are replayable.
 * @param {string} room
 * @param {Record<Topic,Stream>} streams
 * @param {(path:string)=>WebSocket} [open]
 */
export function connect(room, streams, open = path => new WebSocket(`ws://${location.host}${path}`)) {
  const path = `/api/room/${roomKey(room)}/ws`;
  /** @type {Map<string, Pending>} */
  const pending = new Map();
  /** @type {WebSocket | undefined} */
  let socket;
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let timer;
  let delay = 1000;

  function stop() {
    clearTimeout(timer);
    const previous = socket;
    socket = undefined;
    previous?.close();

    for (const [id, task] of pending) {
      clearTimeout(task.timer);
      const message = task.command.type === 'recall_query' || task.command.type === 'subscribe'
        ? 'Room disconnected.' : `Outcome unknown. Check before resending. Request ${id}`;
      task.reject(new Error(message));
    }
    pending.clear();
  }

  /** @param {string} reason */
  function reconnect(reason) {
    stop();
    for (const topic of topics) streams[topic].set({ phase: 'Failed', reason: `${reason} Reconnecting…` });

    timer = setTimeout(start, delay);
    delay = Math.min(delay * 2, 15000);
  }

  function start() {
    for (const topic of topics) streams[topic].set({ phase: 'Loading' });

    const current = open(path);
    socket = current;
    timer = setTimeout(() => reconnect('Connection timed out.'), 10000);
    current.onclose = () => {
      if (socket === current) reconnect('Room disconnected.');
    };
    current.onopen = () => {
      if (socket !== current) return;

      clearTimeout(timer);
      for (const topic of topics) {
        send({ type: 'subscribe', topic }).catch(error => {
          if (socket === current) reconnect(error.message);
        });
      }
    };
    current.onmessage = event => {
      if (socket !== current) return;

      try {
        receive(record(JSON.parse(text(event.data))));
      } catch {
        // Never surface parse exceptions: they can include the raw frame.
        reconnect('Room stream out of sync.');
      }
    };
  }

  /** @param {Command} command @returns {Promise<Reply>} */
  async function send(command) {
    if (!socket || socket.readyState !== WebSocket.OPEN) throw new Error('Room not connected.');
    if (command.type !== 'subscribe' && !ready()) throw new Error('Waiting for room snapshots.');

    const request_id = crypto.randomUUID();
    socket.send(JSON.stringify({ version: 1, meta: { request_id, room }, command }));

    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reconnect('Host reply timed out.'), 40000);
      pending.set(request_id, { command, resolve, reject, timer });
    });
  }

  /** @param {Record<string,unknown>} frame */
  function receive(frame) {
    if (frame.version !== 1) throw new Error('Protocol mismatch.');

    const body = record(frame.body);

    if (body.kind === 'event') {
      const meta = record(body.meta);
      const topic = topicKey(meta.projection_id);
      const panel = streams[topic];
      const next = advance(panel.state, count(meta.sequence), update(topic, body.event));

      if (next !== panel.state) panel.set(next);
      return;
    }

    const id = text(frame.request_id);
    const task = pending.get(id);

    if (!task) throw new Error('Reply to an unknown request.');
    if (body.kind === 'error') {
      task.reject(new Error(`${text(body.message)} (${text(body.code)})`));
    } else {
      const response = reply(task.command, body);

      if (response.type === 'subscribed') {
        const { topic, sequence, snapshot } = response;
        streams[topic].set({ phase: 'Live', value: { sequence, events: snapshot } });
        if (ready()) delay = 1000;
      }
      task.resolve(response);
    }

    clearTimeout(task.timer);
    pending.delete(id);
  }

  function ready() {
    return topics.every(topic => streams[topic].state.phase === 'Live');
  }

  start();

  return {
    room, ready,
    /** @param {Exclude<Command, {type:'subscribe'}>} command */
    request: command => send(command),
    close() {
      stop();
      for (const topic of topics) streams[topic].set({ phase: 'Idle' });
    },
  };
}
