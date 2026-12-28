export class NativeAppDriver {
  constructor({ client, window }) {
    if (!client) {
      throw new Error('NativeAppDriver drives the app through its automation server; create it with createWindowDriver({ appPath, client })');
    }
    this.client = client;
    this.window = window;
  }

  async #pointer(action, payload, opts) {
    const receipt = await this.client.request(action, payload);
    if (!receipt.matched && !opts.allowMiss) {
      throw new Error(`${action} on ${JSON.stringify(payload.target)} landed on ${receipt.landed ?? 'nothing'}; pass { allowMiss: true } when that is the point`);
    }
    return receipt;
  }

  click(target, opts = {}) {
    return this.#pointer('press', { target, ...(opts.at ? { at: opts.at } : {}) }, opts);
  }

  doubleClick(target, opts = {}) {
    return this.#pointer('double_press', { target, ...(opts.at ? { at: opts.at } : {}) }, opts);
  }

  hover(target, opts = {}) {
    return this.#pointer('hover', { target, ...(opts.at ? { at: opts.at } : {}) }, opts);
  }

  async drag(fromTarget, to, opts = {}) {
    const end = to?.by ? { by: to.by } : to?.at ? { by: await this.#offsetTo(fromTarget, opts.at, to) } : { to };
    return this.#pointer('drag', { target: fromTarget, ...end, ...(opts.at ? { at: opts.at } : {}) }, opts);
  }

  async #offsetTo(fromTarget, fromAt = [0.5, 0.5], { target, at }) {
    const point = ({ rect: [x, y, w, h] }, [fx, fy]) => [x + w * fx, y + h * fy];
    const [sx, sy] = point(await this.waitFor(fromTarget), fromAt);
    const [ex, ey] = point(await this.waitFor(target), at);
    return [ex - sx, ey - sy];
  }

  scroll(target, dy) {
    return this.client.request('scroll', { target, dy });
  }

  holdKeys(mods) {
    return this.client.request('hold', { mods });
  }

  pressKey(chord) {
    return this.client.request('key', { chord });
  }

  typeInto(target, text) {
    return this.client.request('type', { target, text });
  }

  run(name) {
    return this.client.request('run', { name });
  }

  find(target) {
    return this.client.request('find', { target });
  }

  waitFor(target, { gone = false, timeoutMs } = {}) {
    return this.client.request('wait', { target, gone, ...(timeoutMs ? { timeout_ms: timeoutMs } : {}) });
  }

  state(of, { includes, expect, timeoutMs } = {}) {
    return this.client.request('state', { of, ...(includes ? { includes } : {}), ...(expect ? { expect } : {}), ...(timeoutMs ? { timeout_ms: timeoutMs } : {}) });
  }

  tree() {
    return this.client.request('tree');
  }

  atRest({ timeoutMs } = {}) {
    return this.client.request('at_rest', timeoutMs ? { timeout_ms: timeoutMs } : {});
  }

  mainWindowId(opts) {
    return this.window.mainWindowId(opts);
  }

  waitForMainWindow(...args) {
    return this.window.waitForMainWindow(...args);
  }

  menuKeys() {
    return this.window.menuKeys();
  }

  parkWindow(...args) {
    return this.window.parkWindow(...args);
  }

  async setWindowBounds(bounds) {
    const { logicalBounds } = await this.client.request('set_window_bounds', { logicalBounds: bounds });
    return logicalBounds;
  }

  async widenWindow(width) {
    const { logicalBounds } = await this.client.request('get_window_bounds', {});
    return this.setWindowBounds({ ...logicalBounds, width });
  }

  parkPointerBeside(...args) {
    return this.window.parkPointerBeside(...args);
  }

  async waitForTileWindow({ shown, timeoutMs = 10_000, pollIntervalMs = 100 }) {
    const deadline = Date.now() + timeoutMs;
    let last = [];
    while (Date.now() < deadline) {
      const { windows } = await this.client.request('native_windows', {});
      const visible = new Set(await this.window.shownWindowIds());
      last = windows.filter((w) => w.label !== 'main').map((w) => ({ ...w, shown: visible.has(w.id) }));
      if (last.length === 1 && last[0].shown === shown) return last[0];
      await new Promise((resolve) => setTimeout(resolve, pollIntervalMs));
    }
    throw new Error(`waited ${timeoutMs} ms for one tile window ${shown ? 'shown' : 'hidden'}; the app has ${JSON.stringify(last)}`);
  }

  async screenshot(outputPath) {
    const windowId = await this.mainWindowId();
    if (!windowId) {
      throw new Error('the native app reports no window to capture');
    }
    await this.client.request('drawn');
    return this.window.screenshot(outputPath, { windowId });
  }

  frontmostBundleId() {
    return this.window.frontmostBundleId();
  }
}
