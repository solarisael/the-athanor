// @ts-check

/** The browser consumes only these commands and projections from crates/protocol.
 * @typedef {'chat'|'receipts'} Topic
 * @typedef {{type:'chat_delta', turn_id:string, text:string, phase:string}
 *   | {type:'receipt_delta', request_id:string, operation:string}
 *   | {type:'knock_delivered', knock_id:string, from_room:string}
 *   | {type:'spirit_changed', room:string, state:string}} Update
 * @typedef {{type:'subscribe', topic:Topic}
 *   | {type:'chat_say', turn_id:string, text:string}
 *   | {type:'recall_query', query:string}
 *   | {type:'hallway_post', hallway:string, body:string}
 *   | {type:'hallway_knock_create', target_room:string, prompt:string, ttl_secs:number}} Command
 * @typedef {{id:string, title:string, excerpt:string, score:number, amendments?:string[]}} Hit
 * @typedef {{type:'subscribed', topic:Topic, sequence:number, snapshot:Update[]}
 *   | {type:'chat_say', turn_id:string, phase:string}
 *   | {type:'recall', hits:Hit[]}
 *   | {type:'hallway_post', sequence:number}
 *   | {type:'hallway_knock_create', knock_id:string}} Reply
 */

function invalid() { throw new Error('Unexpected Host response.'); }

/** @param {unknown} value @returns {Record<string,unknown>} */
export function record(value) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) invalid();

  return /** @type {Record<string,unknown>} */ (value);
}

/** @param {unknown} value */
export function text(value) {
  if (typeof value !== 'string') throw new Error('Expected text from the Host.');

  return value;
}

/** @param {unknown} value */
export function count(value) {
  if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < 0) {
    throw new Error('Invalid Host counter.');
  }

  return value;
}

/** @template T @param {unknown} value @param {(item:unknown) => T} parse */
export function list(value, parse) {
  if (!Array.isArray(value)) throw new Error('Expected a list from the Host.');

  return value.map(parse);
}

/** @param {unknown} value */
export function roomKey(value) {
  const key = text(value);

  if (key.length > 64 || !/^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/.test(key) || key === 'all' || key === 'house') {
    throw new Error('Invalid room key.');
  }

  return key;
}

/** @param {unknown} topic @returns {Topic} */
export function topicKey(topic) {
  if (topic === 'chat' || topic === 'receipts') return topic;

  throw new Error('Unknown room stream.');
}

/** @param {Topic} topic @param {unknown} value @returns {Update} */
export function update(topic, value) {
  const row = record(value);
  const type = row.type;

  if (topic === 'chat' && type === 'chat_delta') {
    return { type, text: text(row.text), phase: text(row.phase), turn_id: text(row.turn_id) };
  }
  if (topic === 'receipts') {
    switch (type) {
      case 'receipt_delta': return { type, request_id: text(row.request_id), operation: text(row.operation) };
      case 'knock_delivered': return { type, knock_id: text(row.knock_id), from_room: roomKey(row.from_room) };
      case 'spirit_changed': return { type, room: roomKey(row.room), state: text(row.state) };
    }
  }

  throw new Error('Update does not belong to this stream.');
}

/** @param {unknown} value @returns {Hit} */
function hit(value) {
  const row = record(value);
  const score = row.score;

  if (typeof score !== 'number' || !Number.isFinite(score)) throw new Error('Invalid memory score.');

  const amendments = row.amendments === undefined ? undefined : list(row.amendments, text);
  return { id: text(row.id), title: text(row.title), excerpt: text(row.excerpt), score, amendments };
}

/** @param {Command} command @param {Record<string,unknown>} body @returns {Reply} */
export function reply(command, body) {
  const type = body.type;

  if (body.kind !== 'response') invalid();
  switch (command.type) {
    case 'subscribe': {
      if (type !== 'subscribed' || command.topic !== body.topic) break;

      const topic = command.topic;
      const snapshot = list(body.snapshot, item => update(topic, item));
      const sequence = count(body.sequence);

      if (snapshot.length > sequence) invalid();

      return { type, topic, sequence, snapshot };
    }
    case 'recall_query':
      if (type === 'recall') return { type, hits: list(body.hits, hit) };
      break;
    case 'chat_say':
      if (type === 'chat_say' && command.turn_id === body.turn_id) {
        return { type, turn_id: command.turn_id, phase: text(body.phase) };
      }
      break;
    case 'hallway_post':
      if (type === 'hallway_post') return { type, sequence: count(body.sequence) };
      break;
    case 'hallway_knock_create':
      if (type === 'hallway_knock_create') return { type, knock_id: text(body.knock_id) };
  }

  throw new Error('Reply does not match the request.');
}
