// The options sweep: runs each case's options through the genuine TS Agent SDK's query() with one string prompt,
// against the scripted CLI, in the order the case file lists them, in this one node process. It writes, per case,
// the error that ended it and the process logs it claimed; scripts/sdk-parity reads what each process received.
// Usage: node sweep.mjs <sweep-run.json>
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { spawn } from 'node:child_process';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const run = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const sdk = await import(pathToFileURL(run.sdk).href);
const errorText = ['message', 'telemetryMessage', 'stack'];

function fatal(message) {
  process.stderr.write('sdk-parity sweep: ' + message + '\n');
  process.exit(3);
}

function errorData(source, err) {
  const data = { source, name: err?.name ?? typeof err };
  if (err && typeof err === 'object') {
    for (const [key, value] of Object.entries(err)) {
      if (!errorText.includes(key)) data[key] = value;
    }
  }
  return data;
}

function claimed() {
  return readdirSync(run.tap).filter((name) => /^\d+$/.test(name)).map(Number);
}

const markers = {
  '$fn:canUseTool': () => async (toolName, input) => ({ behavior: 'allow', updatedInput: input }),
  '$fn:onElicitation': () => async () => ({ action: 'decline' }),
  '$fn:onUserDialog': () => async () => ({ behavior: 'cancelled' }),
  '$fn:stderr': () => () => {},
  '$fn:hook': () => async () => ({}),
  '$fn:abortController': () => new AbortController(),
  '$fn:abortedController': () => {
    const controller = new AbortController();
    controller.abort();
    return controller;
  },
  '$fn:spawn': () => ({ command, args, cwd, env, signal }) => spawn(command, args, { cwd, env, signal, stdio: ['pipe', 'pipe', 'pipe'] }),
  '$fn:sessionStore': () => new sdk.InMemorySessionStore(),
  '$fn:sdkServerInstance': () => sdk.createSdkMcpServer({ name: 'sweep', version: '1.0.0', tools: [] }).instance,
  '$claude': () => run.executable,
  '$missing': () => run.missing,
};

function realize(value) {
  if (typeof value === 'string' && value in markers) return markers[value]();
  if (typeof value === 'string' && value.startsWith('$parent:')) {
    const name = value.slice(8);
    if (process.env[name] === undefined) fatal('$parent:' + name + ' names a variable the parent environment does not hold');
    return process.env[name];
  }
  if (Array.isArray(value)) return value.map(realize);
  if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, realize(v)]));
  return value;
}

const results = [];
for (const c of JSON.parse(readFileSync(run.cases, 'utf8'))) {
  const options = realize(c.options);
  if (!('pathToClaudeCodeExecutable' in options)) options.pathToClaudeCodeExecutable = run.executable;
  if (options.env !== undefined) {
    const dropped = run.isolation.filter((name) => options.env[name] !== process.env[name]);
    if (dropped.length > 0) fatal(c.id + ': an env option keeps the run isolated: give ' + dropped.join(', ') + ' as "$parent:<name>"');
  }
  const before = new Set(claimed());
  let error = null;
  let q;
  try {
    q = sdk.query({ prompt: run.prompt, options });
  } catch (err) {
    error = errorData('options', err);
  }
  if (q) {
    try {
      for await (const message of q) void message;
    } catch (err) {
      error = errorData('query', err);
    }
  }
  results.push({ id: c.id, error, procs: claimed().filter((n) => !before.has(n)).sort((a, b) => a - b) });
}
writeFileSync(run.out, JSON.stringify(results) + '\n');
