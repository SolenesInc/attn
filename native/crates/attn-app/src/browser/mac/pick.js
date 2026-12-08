(() => {
  const doc = document;
  const win = window;
  const post = (said) => win.webkit.messageHandlers.attnArtifactPick.postMessage(JSON.stringify(said));
  const shielded = ['pointerdown', 'pointerup', 'pointermove', 'pointerover', 'pointerout', 'pointerenter', 'pointerleave', 'pointercancel', 'mousedown', 'mouseup', 'mousemove', 'mouseover', 'mouseout', 'mouseenter', 'mouseleave', 'click', 'dblclick', 'auxclick', 'contextmenu', 'touchstart', 'touchend', 'touchmove'];
  let host = null;
  let shield = null;
  let outline = null;
  let told = 'off';
  let picked = null;
  const place = () => {
    if (!outline) return;
    if (told === 'off' || !picked || !picked.isConnected) {
      outline.style.display = 'none';
      return;
    }
    const r = picked.getBoundingClientRect();
    Object.assign(outline.style, { display: 'block', left: r.left + 'px', top: r.top + 'px', width: r.width + 'px', height: r.height + 'px' });
  };
  const mounted = () => {
    if (host && host.isConnected) return true;
    if (!doc.documentElement) return false;
    host = doc.createElement('attn-pick');
    host.setAttribute('style', 'all:initial!important;position:fixed!important;inset:0!important;z-index:2147483647!important;pointer-events:none!important;display:block!important');
    const root = host.attachShadow({ mode: 'closed' });
    root.innerHTML = '<style>#s{display:none;position:fixed;inset:0;cursor:crosshair;pointer-events:auto}#o{display:none;position:fixed;box-sizing:border-box;outline:2px solid #f5a524;background:#f5a52422;pointer-events:none}</style><div id=s></div><div id=o></div>';
    shield = root.getElementById('s');
    outline = root.getElementById('o');
    doc.documentElement.append(host);
    return true;
  };
  const apply = () => {
    if (told === 'off' && !host) return;
    if (!mounted()) {
      doc.addEventListener('DOMContentLoaded', apply, { once: true });
      return;
    }
    shield.style.display = told === 'off' ? 'none' : 'block';
    place();
  };
  const under = (x, y) => doc.elementsFromPoint(x, y).find((el) => el !== host) ?? null;
  const textOf = (el) => String(el.innerText || el.value || el.placeholder || el.alt || el.getAttribute('aria-label') || '').slice(0, 400);
  const pathOf = (el) => {
    const steps = [];
    for (let at = el; at && at.localName && steps.length < 3; at = at.parentElement) {
      const mark = at.id ? '#' + at.id : at.classList[0] ? '.' + at.classList[0] : '';
      steps.unshift(at.localName + mark);
    }
    return steps.join(' > ');
  };
  const pick = (event) => {
    const el = under(event.clientX, event.clientY);
    if (!el) return;
    picked = el;
    place();
    const r = el.getBoundingClientRect();
    post({
      pick: {
        text: textOf(el),
        path: pathOf(el),
        rect: [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)],
        window: [win.innerWidth, win.innerHeight],
      },
    });
  };
  for (const type of shielded) {
    win.addEventListener(
      type,
      (event) => {
        if (!host || event.target !== host) return;
        event.stopImmediatePropagation();
        event.preventDefault();
        if (type === 'pointerup' && event.isTrusted && (told === 'armed' || told === 'marked')) pick(event);
      },
      { capture: true },
    );
  }
  win.addEventListener('scroll', () => picked && place(), { capture: true, passive: true });
  win.addEventListener('resize', () => picked && place());
  win.__attnPick = {
    set(layer) {
      if (layer === 'armed' || layer === 'off') picked = null;
      told = layer;
      apply();
    },
  };
  post({ loaded: true });
})();
