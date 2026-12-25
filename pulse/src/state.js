// @ts-check

/**
 * @template T
 * @typedef {{phase:'Idle'} | {phase:'Loading'} | {phase:'Live', value:T} | {phase:'Failed', reason:string}} State
 */

/** @template T */
export class Panel {
  /** @type {State<T>} */
  #state = { phase: 'Idle' };

  /** @param {(state:State<T>) => void} render */
  constructor(render) {
    this.render = render;
  }

  get state() { return this.#state; }

  /** @param {State<T>} next */
  set(next) {
    this.#state = next;
    this.render(next);
  }

  /** A reset or newer refresh retires the old request, even on failure.
   * @param {() => Promise<T>} read
   */
  async load(read) {
    const request = /** @type {const} */ ({ phase: 'Loading' });
    this.set(request);

    /** @type {State<T>} */
    let result;
    try {
      result = { phase: 'Live', value: await read() };
    } catch (error) {
      result = { phase: 'Failed', reason: error instanceof Error ? error.message : 'Request failed.' };
    }

    if (this.#state === request) this.set(result);
  }
}

/**
 * @typedef {import('./protocol.js').Update} Update
 * @typedef {{sequence:number, events:Update[]}} Projection
 */

/** @param {State<Projection>} state @param {number} sequence @param {Update} event
 * @returns {State<Projection>}
 */
export function advance(state, sequence, event) {
  if (state.phase !== 'Live') throw new Error('No snapshot for this stream.');
  if (sequence <= state.value.sequence) return state;
  if (sequence !== state.value.sequence + 1) throw new Error('Missing room updates.');

  // Retain the same history as sessions::hub on reconnect.
  const events = state.value.events.slice(-31);
  events.push(event);

  return { phase: 'Live', value: { sequence, events } };
}
