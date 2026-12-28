// @ts-check
import { expect, test } from 'bun:test';
import { parseHTML } from 'linkedom';
import { Panel, advance } from '../src/state.js';
import { reply } from '../src/protocol.js';
import { lines, memories, status } from '../src/render.js';

function surface() {
  return parseHTML('<html><body></body></html>').document.body;
}

test('a late result cannot restore stale room contents over a failure or a newer read', async () => {
  const node = surface();
  /** @type {Panel<string>} */
  const panel = new Panel(state => {
    status(node, state);
    if (state.phase === 'Live') node.textContent = state.value;
  });

  expect(panel.state.phase).toBe('Idle');
  const old = Promise.withResolvers();
  const stale = panel.load(() => old.promise);
  expect(node.getAttribute('aria-busy')).toBe('true');
  await panel.load(async () => { throw new Error('room refused'); });
  old.resolve('private old room');
  await stale;
  expect(node.dataset.phase).toBe('Failed');
  expect(node.getAttribute('aria-busy')).toBe('false');
  expect(node.textContent).toBe('room refused');

  const pending = panel.load(async () => 'stale result');
  panel.set({ phase: 'Idle' });
  await pending;
  expect(node.textContent).toBe('');
  const late = Promise.withResolvers();
  const previous = panel.load(() => late.promise);
  await panel.load(async () => 'new room');
  late.resolve('previous room');
  await previous;
  expect(node.dataset.phase).toBe('Live');
  expect(node.textContent).toBe('new room');
});

test('Recall keeps corrections in order as literal text', () => {
  const result = reply({ type: 'recall_query', query: 'beacon' }, {
    kind: 'response', type: 'recall',
    hits: [{ id: '7', title: 'Beacon', score: 1, excerpt: 'Lit', amendments: ['Dark', '<b>Lit again</b>'] }],
  });
  if (result.type !== 'recall') throw new Error('Missing recall');
  const node = surface();
  memories(node, result.hits);
  expect(node.querySelector('article div')?.textContent).toBe('Lit\nCorrection: Dark\nCorrection: <b>Lit again</b>');
  expect(node.querySelector('b')).toBeNull();
});

test('Host prose and refusal text cannot create markup or clickable Markdown', () => {
  const node = surface();
  const attack = '<img src=x onerror=alert(1)> [open](javascript:alert(1))';
  memories(node, [{ title: '<svg onload=alert(1)>', id: 'memory', excerpt: attack, score: 0.5 }]);
  expect(node.querySelector('h3')?.textContent).toBe('<svg onload=alert(1)>');
  expect(node.querySelector('article div')?.textContent).toBe(attack);
  expect(node.querySelector('img, svg, a')).toBeNull();

  const turn = crypto.randomUUID();
  const chat = 'chat: ' + attack;
  lines(node, { sequence: 1, events: [{ type: 'chat_delta', phase: 'settled', turn_id: turn, text: chat }] });
  expect(node.querySelector('article small')?.textContent).toContain(turn);
  expect(node.querySelector('article div')?.textContent).toBe(chat);
  expect(node.querySelector('h3')).toBeNull();
  expect(node.querySelector('img, a')).toBeNull();
  status(node, { phase: 'Failed', reason: attack });
  expect(node.textContent).toBe(attack);
  expect(node.childElementCount).toBe(0);
});

test('resubscription refuses deltas before its cut, ignores repeats and refuses gaps', () => {
  /** @type {import('../src/protocol.js').Update} */
  const line = { type: 'chat_delta', phase: 'settled', turn_id: crypto.randomUUID(), text: 'written once' };
  /** @type {import('../src/state.js').State<import('../src/state.js').Projection>} */
  const snapshot = { phase: 'Live', value: { sequence: 7, events: [] } };
  const live = advance(snapshot, 8, line);

  expect(advance(live, 8, line)).toEqual({ phase: 'Live', value: { sequence: 8, events: [line] } });
  expect(() => advance(live, 10, line)).toThrow('Missing');
  expect(() => advance({ phase: 'Loading' }, 9, line)).toThrow('snapshot');
  expect(() => reply({ type: 'subscribe', topic: 'receipts' }, {
    kind: 'response', type: 'subscribed', topic: 'receipts', sequence: 1, snapshot: [line],
  })).toThrow('stream');
});
