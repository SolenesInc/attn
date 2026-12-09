'use strict';
const artifact = location.protocol + '//' + location.host.slice('attn.'.length);
const shownQuoteChars = 60;
// The pick layer cuts an element's text to 400 characters (pick.js, as the Mac app's); a forged answer is held to the same.
const pickedChars = 400;
// Firefox with "Prevent this page from creating additional dialogs" ticked answers a prompt in 0 ms (5 of 5), and no prompt
// it showed closed before 594 ms with Escape held down (5 runs); Chromium has no such checkbox (s-5227f5, 9 December).
const unshownPromptMs = 100;
const framed = 'allow-scripts allow-same-origin allow-forms allow-modals allow-downloads allow-pointer-lock';
const $ = (id) => document.getElementById(id);
const main = document.querySelector('main');
const cover = $('cover');
const outline = $('outline');
const state = { shown: 0, latest: 0, receiver: false, layer: false, commenting: false, asking: null, comments: [], sending: false, withdrawn: false, unshown: false, said: '' };
let frame = null;
let asks = 0;

const quote = (text) => {
  const chars = Array.from(text.split(/\s+/).filter(Boolean).join(' '));
  if (chars.length === 0) return 'an element with no text';
  return chars.length > shownQuoteChars ? '“' + chars.slice(0, shownQuoteChars).join('') + '…”' : '“' + chars.join('') + '”';
};

const counted = (n, one, many) => (n === 1 ? one : many.replace('N', n));

const draw = () => {
  const n = state.comments.length;
  $('version').textContent = state.shown ? 'version ' + state.shown : '';
  $('newer').hidden = state.withdrawn || state.latest <= state.shown;
  $('newer').textContent = 'New version ' + state.latest;
  $('comment').hidden = !state.commenting && !(state.receiver && state.layer && !state.withdrawn);
  $('comment').textContent = state.commenting ? 'Done' : 'Comment';
  $('send').hidden = n === 0;
  $('send').disabled = state.sending;
  $('send').textContent = state.sending ? 'Sending…' : counted(n, 'Send 1 comment', 'Send N comments');
  $('said').textContent = state.said || (state.commenting ? 'Click what you want to comment on in the artifact.' : '');
  cover.hidden = !(state.commenting && state.layer);
  $('unshown').hidden = !state.unshown;
  $('gathered').hidden = n === 0;
  $('gathered').replaceChildren(
    ...state.comments.map((comment, i) => {
      const item = document.createElement('li');
      const on = document.createElement('q');
      on.textContent = 'On ' + quote(comment.text) + ': ';
      const remove = document.createElement('button');
      remove.textContent = 'Remove';
      remove.addEventListener('click', () => {
        state.comments.splice(i, 1);
        draw();
      });
      item.append(on, comment.words, remove);
      return item;
    }),
  );
};

const show = (version) => {
  state.shown = version;
  state.layer = false;
  outline.hidden = true;
  frame?.remove();
  frame = document.createElement('iframe');
  frame.setAttribute('sandbox', framed);
  frame.title = document.title;
  frame.src = artifact + '/pick/' + version + location.hash;
  main.prepend(frame);
  draw();
};

const typed = (pick) => {
  const asked = performance.now();
  const words = window.prompt('Comment on ' + quote(pick.text) + '. What should the agent change here?');
  return { words, unshown: words === null && performance.now() - asked < unshownPromptMs };
};

const write = (pick, version) => {
  Object.assign(outline.style, { left: pick.box.x + 'px', top: pick.box.y + 'px', width: pick.box.width + 'px', height: pick.box.height + 'px' });
  outline.hidden = false;
  requestAnimationFrame(() =>
    requestAnimationFrame(() => {
      const { words, unshown } = typed(pick);
      outline.hidden = true;
      state.unshown = unshown;
      if (words === null) state.commenting = false;
      else if (words.trim()) state.comments.push({ version, ...pick, words: words.trim() });
      draw();
    }),
  );
};

const picked = (told) => {
  const rect = Array.isArray(told.rect) ? told.rect.map(Number) : [];
  if (rect.length !== 4 || !rect.every(Number.isFinite)) return null;
  const [x, y, width, height] = rect.map(Math.round);
  return { text: String(told.text ?? '').slice(0, pickedChars), path: String(told.path ?? '').slice(0, pickedChars), box: { x, y, width, height } };
};

const leave = () => {
  state.commenting = false;
  state.asking = null;
  outline.hidden = true;
  draw();
};

const pointOf = (event) => {
  const box = cover.getBoundingClientRect();
  return [event.clientX - box.left, event.clientY - box.top];
};

cover.addEventListener('click', (event) => {
  if (!outline.hidden) return;
  state.asking = ++asks;
  frame.contentWindow.postMessage({ pick: { n: state.asking, at: pointOf(event) } }, artifact);
});

cover.addEventListener('wheel', (event) => frame.contentWindow.postMessage({ scroll: { at: pointOf(event), by: [event.deltaX, event.deltaY] } }, artifact), { passive: true });

addEventListener('message', (event) => {
  if (!frame || event.source !== frame.contentWindow || event.origin !== artifact) return;
  const told = event.data ?? {};
  if (told.loaded) {
    state.layer = true;
    draw();
    return;
  }
  if (!state.commenting || !told.pick || state.asking === null || told.pick.n !== state.asking) return;
  state.asking = null;
  const pick = picked(told.pick);
  if (pick) write(pick, state.shown);
});

addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && state.commenting) leave();
});

$('comment').addEventListener('click', () => {
  if (state.commenting) return leave();
  state.commenting = true;
  state.unshown = false;
  state.said = '';
  draw();
});

$('newer').addEventListener('click', () => show(state.latest));

$('send').addEventListener('click', async () => {
  const n = state.comments.length;
  state.sending = true;
  state.said = '';
  draw();
  let refused = '';
  try {
    const answer = await fetch('/comment', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ window: { width: main.clientWidth, height: main.clientHeight }, comments: state.comments }),
    });
    if (!answer.ok) refused = (await answer.text()).trim() || 'the daemon answered ' + answer.status;
  } catch {
    refused = 'the daemon did not answer, so the comments may not have gone';
  }
  state.sending = false;
  state.said = refused || counted(n, 'Sent 1 comment.', 'Sent N comments.');
  if (!refused) {
    state.comments = [];
    state.commenting = false;
    state.asking = null;
    outline.hidden = true;
  }
  draw();
});

$('unshown').querySelector('a').href = location.href;

const events = new EventSource('/events');
events.addEventListener('receiver', (event) => {
  state.receiver = event.data === 'true';
  draw();
});
events.addEventListener('version', (event) => {
  state.latest = Number(event.data);
  if (state.shown) draw();
  else show(state.latest);
});
events.addEventListener('withdrawn', () => {
  events.close();
  state.withdrawn = true;
  state.commenting = false;
  state.said = 'This artifact was withdrawn.';
  frame?.remove();
  frame = null;
  draw();
});
