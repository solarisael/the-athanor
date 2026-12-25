// @ts-check
import { expect, test } from 'bun:test';
import { connect } from '../src/room.js';
import { Panel } from '../src/state.js';
import { record, list, roomKey } from '../src/protocol.js';

/** @typedef {import('../src/state.js').Projection} Projection */

test('Pulse reopens both subscriptions through the sandbox proxy and can recall after reconnect', async () => {
  const { SANDBOX_PROXY_URL, SANDBOX_MODE } = process.env;

  if (!SANDBOX_PROXY_URL || !/^http:\/\/127\.0\.0\.1:\d+\/?$/.test(SANDBOX_PROXY_URL) ||
      !['postgres', 'vault'].includes(SANDBOX_MODE ?? '')) throw new Error('Run with verify_doors.sh');

  const { origin, host } = new URL(SANDBOX_PROXY_URL);
  const layout = record(await (await fetch(`${origin}/api/layout`)).json());
  const health = record(await (await fetch(`${origin}/api/health`)).json());
  expect(list(layout.rooms, roomKey)).toContain('study');
  expect(health.mode).toBe(SANDBOX_MODE);

  /** @type {WebSocket[]} */
  const sockets = [];
  /** @type {string[]} */
  const history = [];
  let signal = Promise.withResolvers();
  /** @type {Panel<Projection>} */
  const chat = new Panel(state => history.push(state.phase));
  /** @type {Panel<Projection>} */
  const receipts = new Panel(state => {
    if (state.phase === 'Live' && chat.state.phase === 'Live') signal.resolve(undefined);
  });
  const room = connect('study', { chat, receipts }, path => {
    // The DOM constructor declaration omits Bun's custom handshake headers.
    const BunSocket = /** @type {typeof WebSocket & (new (url:string, options:{headers:HeadersInit})=>WebSocket)} */ (WebSocket);
    const socket = new BunSocket(`ws://${host}${path}`, { headers: { Origin: origin } });
    sockets.push(socket);

    return socket;
  });

  try {
    await signal.promise;
    signal = Promise.withResolvers();
    sockets[0].close();
    await signal.promise;
    expect(history).toEqual(['Loading', 'Live', 'Failed', 'Loading', 'Live']);
    expect(sockets).toHaveLength(2);
    const result = await room.request({ type: 'recall_query', query: 'lighthouse' });
    expect(result.type).toBe('recall');
  } finally {
    room.close();
  }
  expect(chat.state.phase).toBe('Idle');
  expect(receipts.state.phase).toBe('Idle');
});
