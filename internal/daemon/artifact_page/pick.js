(() => {
  const outer = location.protocol + '//attn.' + location.host;
  document.currentScript.remove();
  if (parent === window) return;
  const textOf = (el) => String(el.innerText || el.value || el.placeholder || el.alt || el.getAttribute('aria-label') || '').slice(0, 400);
  const pathOf = (el) => {
    const steps = [];
    for (let at = el; at && at.localName && steps.length < 3; at = at.parentElement) {
      const mark = at.id ? '#' + at.id : at.classList[0] ? '.' + at.classList[0] : '';
      steps.unshift(at.localName + mark);
    }
    return steps.join(' > ');
  };
  const scroll = (x, y, dx, dy) => {
    for (let el = document.elementFromPoint(x, y); el; el = el.parentElement) {
      const left = el.scrollLeft;
      const top = el.scrollTop;
      el.scrollBy(dx, dy);
      if (el.scrollLeft !== left || el.scrollTop !== top) return;
    }
    scrollBy(dx, dy);
  };
  addEventListener('message', (event) => {
    if (event.source !== parent || event.origin !== outer) return;
    const { pick, scroll: moved } = event.data ?? {};
    if (moved) {
      scroll(moved.at[0], moved.at[1], moved.by[0], moved.by[1]);
      return;
    }
    const el = pick && document.elementFromPoint(pick.at[0], pick.at[1]);
    if (!el) return;
    const r = el.getBoundingClientRect();
    parent.postMessage({ pick: { n: pick.n, text: textOf(el), path: pathOf(el), rect: [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)] } }, outer);
  });
  parent.postMessage({ loaded: true }, outer);
})();
