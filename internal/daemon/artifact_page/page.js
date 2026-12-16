'use strict';
const artifact = location.protocol + '//' + location.host.slice('attn.'.length);
const shownQuoteChars = 60;
// The pick layer cuts an element's text to 400 characters (pick.js, as the Mac app's); a forged answer is held to the same.
const pickedChars = 400;
const boxGap = 8;
const framed = 'allow-scripts allow-same-origin allow-forms allow-modals allow-downloads allow-pointer-lock';
const $ = (id) => document.getElementById(id);
const main = document.querySelector('main');
const cover = $('cover');
const outline = $('outline');
const box = $('box');
const words = $('words');
const state = { shown: 0, latest: 0, receiver: false, layer: false, commenting: false, asking: null, writing: null, lost: false, comments: [], sending: false, withdrawn: false, said: '' };
let frame = null;
let asks = 0;

const quote = (text) => {
  const chars = Array.from(text.split(/\s+/).filter(Boolean).join(' '));
  if (chars.length === 0) return 'an element with no text';
  return chars.length > shownQuoteChars ? '“' + chars.slice(0, shownQuoteChars).join('') + '…”' : '“' + chars.join('') + '”';
};

const counted = (n, one, many) => (n === 1 ? one : many.replace('N', n));

const written = () => state.writing !== null && words.value.trim() !== '';

const sendLabel = () => {
  if (state.sending) return 'Sending…';
  return counted(state.comments.length + Number(written()), 'Send 1 comment', 'Send N comments');
};

const draw = () => {
  const n = state.comments.length;
  const count = n + Number(written());
  $('version').textContent = state.shown ? 'version ' + state.shown : '';
  $('newer').hidden = state.withdrawn || state.latest <= state.shown;
  $('newer').textContent = 'New version ' + state.latest;
  $('comment').hidden = !state.commenting && !(state.receiver && state.layer && !state.withdrawn);
  $('comment').textContent = state.commenting ? 'Done' : 'Comment';
  $('send').hidden = count === 0 || state.writing !== null;
  $('send').disabled = state.sending;
  $('send').textContent = sendLabel();
  $('boxsend').hidden = count === 0;
  $('boxsend').disabled = state.sending;
  $('boxsend').textContent = sendLabel();
  $('add').disabled = !written() || state.sending;
  $('said').textContent = state.said || (state.commenting && state.writing === null ? 'Click what you want to comment on in the artifact.' : '');
  cover.hidden = !(state.commenting && state.layer);
  box.hidden = state.writing === null;
  $('lost').hidden = !state.lost || state.writing === null;
  outline.hidden = state.writing === null;
  if (state.writing) $('on').textContent = 'On ' + quote(state.writing.text);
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
  state.writing = null;
  frame?.remove();
  frame = document.createElement('iframe');
  frame.setAttribute('sandbox', framed);
  frame.title = document.title;
  frame.src = artifact + '/pick/' + version + location.hash;
  main.prepend(frame);
  draw();
};

const place = ({ x, y, width, height }) => {
  Object.assign(outline.style, { left: x + 'px', top: y + 'px', width: width + 'px', height: height + 'px' });
  const room = { width: main.clientWidth, height: main.clientHeight };
  const { offsetWidth: w, offsetHeight: h } = box;
  const below = y + height + boxGap;
  const above = y - boxGap - h;
  const top = below + h <= room.height ? below : above >= 0 ? above : room.height - h - boxGap;
  const left = Math.min(Math.max(x, boxGap), room.width - w - boxGap);
  Object.assign(box.style, { left: Math.max(left, 0) + 'px', top: Math.max(top, 0) + 'px' });
};

const write = (pick, version) => {
  if (state.writing === null) words.value = '';
  state.writing = { version, ...pick };
  draw();
  place(pick.box);
  words.focus();
};

const gather = () => {
  if (!written()) return false;
  state.comments.push({ ...state.writing, words: words.value.trim() });
  state.writing = null;
  words.value = '';
  return true;
};

const add = () => {
  if (state.sending || !gather()) return;
  state.said = '';
  draw();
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
  state.writing = null;
  words.value = '';
  draw();
};

const pointOf = (event) => {
  const area = cover.getBoundingClientRect();
  return [event.clientX - area.left, event.clientY - area.top];
};

cover.addEventListener('click', (event) => {
  if (state.sending) return;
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

words.addEventListener('input', draw);
words.addEventListener('blur', () =>
  requestAnimationFrame(() => {
    state.lost = state.writing !== null && frame !== null && document.activeElement === frame;
    draw();
  }),
);
words.addEventListener('focus', () => {
  state.lost = false;
  draw();
});
$('lost').addEventListener('click', () => words.focus());
words.addEventListener('keydown', (event) => {
  if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
  event.preventDefault();
  add();
});

$('comment').addEventListener('click', () => {
  if (state.commenting) return leave();
  state.commenting = true;
  state.said = '';
  draw();
});

$('cancel').addEventListener('click', leave);
$('add').addEventListener('click', add);
$('newer').addEventListener('click', () => show(state.latest));

const send = async () => {
  if (state.sending) return;
  gather();
  const n = state.comments.length;
  if (n === 0) return;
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
    leave();
  }
  draw();
};

$('send').addEventListener('click', send);
$('boxsend').addEventListener('click', send);

const events = new EventSource('/events');
events.addEventListener('receiver', (event) => {
  state.receiver = Boolean(JSON.parse(event.data).to);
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
  state.writing = null;
  state.said = 'This artifact was withdrawn.';
  frame?.remove();
  frame = null;
  draw();
});
