(query, x, y, width, height) => {
  const bar = 48;
  const plain = (text) =>
    text.normalize("NFKD").replace(/\p{M}/gu, "").replace(/\s+/g, " ").toLowerCase();
  const sought = plain(query);
  const inside = (box, x, y) => x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
  const textAt = (document, x, y) => {
    const range = document.createRange();
    const texts = document.createTreeWalker(document, NodeFilter.SHOW_TEXT);
    let near = null;
    while (texts.nextNode()) {
      const text = texts.currentNode;
      range.selectNodeContents(text);
      if (!inside(range.getBoundingClientRect(), x, y)) continue;
      if (![...range.getClientRects()].some((box) => inside(box, x, y))) continue;
      if (plain(text.data).includes(sought)) return { text, x, y };
      const around = text.parentElement?.parentElement?.textContent ?? "";
      if (plain(around).includes(sought)) near = { text, x, y };
    }
    for (const frame of document.querySelectorAll("iframe, frame")) {
      if (!frame.contentDocument) continue;
      const box = frame.getBoundingClientRect();
      const at = [x - box.left - frame.clientLeft, y - box.top - frame.clientTop];
      const found = textAt(frame.contentDocument, ...at);
      if (found) return found;
    }
    return near;
  };
  const past = (at, from, to) => (at < from || at > to ? at - (from + to) / 2 : 0);
  const reveal = (from, x, y) => {
    const document = from.ownerDocument;
    const view = document.defaultView;
    for (let box = from; box && box !== document.scrollingElement; box = box.parentElement) {
      const style = view.getComputedStyle(box);
      if (style.overflow === "visible" || box === document.body) continue;
      const at = box.getBoundingClientRect();
      const [left, top] = [at.left + box.clientLeft, at.top + box.clientTop];
      const [oldLeft, oldTop] = [box.scrollLeft, box.scrollTop];
      box.scrollBy({
        left: past(x, left, left + box.clientWidth),
        top: past(y, top, top + box.clientHeight),
        behavior: "instant",
      });
      x -= box.scrollLeft - oldLeft;
      y -= box.scrollTop - oldTop;
    }
    const outer = view.frameElement;
    const [oldX, oldY] = [view.scrollX, view.scrollY];
    view.scrollBy({
      left: past(x, width / 2, view.innerWidth - width / 2),
      top: past(y, (outer ? 0 : bar) + height / 2, view.innerHeight - height / 2),
      behavior: "instant",
    });
    x -= view.scrollX - oldX;
    y -= view.scrollY - oldY;
    if (outer) {
      const box = outer.getBoundingClientRect();
      reveal(outer, x + box.left + outer.clientLeft, y + box.top + outer.clientTop);
    }
  };
  const [middleX, middleY] = [x + width / 2, y + height / 2];
  const found = textAt(document, middleX, middleY);
  if (found) return reveal(found.text.parentElement, found.x, found.y);
  const elsewhere = [...document.querySelectorAll("iframe, frame")].filter(
    (frame) => !frame.contentDocument && frame.clientWidth && frame.clientHeight,
  );
  if (elsewhere.length === 1) {
    const box = elsewhere[0].getBoundingClientRect();
    reveal(elsewhere[0], (box.left + box.right) / 2, (box.top + box.bottom) / 2);
  } else if (!elsewhere.length && document.scrollingElement) {
    reveal(document.scrollingElement, middleX, middleY);
  }
}
