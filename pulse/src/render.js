// @ts-check

/** @param {HTMLElement} element @param {import('./state.js').State<unknown>} state @param {string} [idle] */
export function status(element, state, idle = '') {
  element.dataset.phase = state.phase;
  element.setAttribute('aria-busy', String(state.phase === 'Loading'));
  switch (state.phase) {
    case 'Idle': element.textContent = idle; break;
    case 'Loading': element.textContent = 'Loading…'; break;
    case 'Failed': element.textContent = state.reason; break;
  }
}

/** Host prose stays literal, including Markdown, URLs and HTML.
 * @param {HTMLElement} target @param {string} caption @param {string} body @param {string} [title]
 */
function entry(target, caption, body, title) {
  const doc = target.ownerDocument;
  const article = doc.createElement('article');
  const meta = doc.createElement('small');
  meta.textContent = caption;
  article.append(meta);

  if (title) {
    const heading = doc.createElement('h3');
    heading.textContent = title;
    article.append(heading);
  }

  const prose = doc.createElement('div');
  prose.dir = 'auto';
  prose.textContent = body;
  article.append(prose);
  target.append(article);
}

/** @param {HTMLElement} target @param {import('./protocol.js').Hit[]} hits */
export function memories(target, hits) {
  target.textContent = hits.length ? `${hits.length} found` : 'No matching memories.';
  for (const hit of hits) {
    const body = hit.amendments?.length
      ? `${hit.excerpt}\nCorrection: ${hit.amendments.join('\nCorrection: ')}`
      : hit.excerpt;
    entry(target, `${hit.id} · Score ${hit.score.toFixed(3)}`, body, hit.title);
  }
}

/** @param {HTMLElement} target @param {import('./state.js').Projection} chat */
export function lines(target, chat) {
  const follow = target.scrollHeight - target.clientHeight - target.scrollTop < 8;
  target.textContent = chat.events.length ? '' : 'No recent messages.';

  for (const event of chat.events) {
    if (event.type === 'chat_delta') entry(target, `${event.phase} · ${event.turn_id}`, event.text);
  }

  if (follow) target.scrollTop = target.scrollHeight;
}

/** @param {HTMLElement} target @param {import('./state.js').Projection} receipts */
export function hallways(target, receipts) {
  target.replaceChildren();
  for (const event of receipts.events.toReversed()) {
    if (event.type === 'knock_delivered') entry(target, `Knock from ${event.from_room}`, event.knock_id);
    if (event.type === 'receipt_delta' && event.operation.startsWith('hallway_')) {
      entry(target, event.operation.replaceAll('_', ' '), event.request_id);
    }
  }

  if (!target.childElementCount) target.textContent = 'No hallway activity in recent room receipts.';
}
