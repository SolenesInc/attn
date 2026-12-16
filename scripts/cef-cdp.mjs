// Spike: talk to a CEF app over its DevTools port.
//   node scripts/cef-cdp.mjs <port> eval '<expression>'   evaluates in the first page
//   node scripts/cef-cdp.mjs <port> contexts              lists the page's execution contexts
//   node scripts/cef-cdp.mjs <port> targets               lists targets
//   node scripts/cef-cdp.mjs <port> fcp                   first-contentful-paint and timeOrigin
const [port, cmd, ...rest] = process.argv.slice(2);
const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
if (cmd === 'targets') {
  for (const t of list) console.log(t.type, t.url, t.title);
  process.exit(0);
}
const page = list.find((t) => t.type === 'page');
if (!page) throw new Error('no page target');
const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0;
const waiting = new Map();
const contexts = [];
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id && waiting.has(msg.id)) waiting.get(msg.id)(msg);
  if (msg.method === 'Runtime.executionContextCreated') contexts.push(msg.params.context);
};
await new Promise((r) => (ws.onopen = r));
const send = (method, params = {}) =>
  new Promise((r) => {
    const n = ++id;
    waiting.set(n, r);
    ws.send(JSON.stringify({ id: n, method, params }));
  });
if (cmd === 'eval') {
  const res = await send('Runtime.evaluate', { expression: rest.join(' '), returnByValue: true, awaitPromise: true });
  console.log(JSON.stringify(res.result?.result?.value ?? res.result ?? res.error));
} else if (cmd === 'contexts') {
  await send('Runtime.enable');
  await new Promise((r) => setTimeout(r, 500));
  for (const c of contexts) console.log(c.id, c.origin, JSON.stringify(c.name), JSON.stringify(c.auxData));
} else if (cmd === 'fcp') {
  const res = await send('Runtime.evaluate', {
    expression: `JSON.stringify({timeOrigin: performance.timeOrigin, fcp: (performance.getEntriesByName('first-contentful-paint')[0]||{}).startTime, url: location.href})`,
    returnByValue: true,
  });
  console.log(res.result.result.value);
}
ws.close();
