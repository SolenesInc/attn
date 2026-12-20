// The reference driver: runs one scenario through the genuine TS Agent SDK and
// writes the raw driver channels. It never normalizes; internal/sdkparity does.
// Usage: node driver.mjs <run.json>
import { spawn } from 'node:child_process';
import { appendFileSync, existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { pathToFileURL } from 'node:url';

const run = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const scenario = JSON.parse(readFileSync(run.scenario, 'utf8'));
const sdk = await import(pathToFileURL(run.sdk).href);
const zod = Object.values(scenario.mcp ?? {}).some((s) => s.createSdkMcpServer) ? await import(pathToFileURL(join(run.zod, 'v4', 'index.js')).href) : null;

const channels = ['yielded', 'callbacks', 'calls', 'errors'];
for (const name of channels) writeFileSync(join(run.out, name + '.jsonl'), '');
const write = (name, value) => appendFileSync(join(run.out, name + '.jsonl'), JSON.stringify(value) + '\n');

const errorText = ['message', 'telemetryMessage', 'stack'];

function errorData(source, err) {
  const data = { source, name: err?.name ?? typeof err };
  const reason = source === 'claimed' ? /^([a-z_]+):/.exec(err?.message ?? '') : null;
  if (reason) data.reason = reason[1];
  if (err instanceof sdk.AbortError) data.instanceOf = 'AbortError';
  if (err && typeof err === 'object') {
    for (const [key, value] of Object.entries(err)) {
      if (!errorText.includes(key)) data[key] = value;
    }
  }
  return data;
}

function fatal(message) {
  process.stderr.write('sdk-parity driver: ' + message + '\n');
  process.exit(3);
}

class Runner {
  counts = new Map();
  awaited = new Map();
  parked = false;
  wake = null;
  quiet = [];

  emit(key) {
    this.counts.set(key, (this.counts.get(key) ?? 0) + 1);
    if (this.wake && this.wake.ready()) {
      const wake = this.wake;
      this.wake = null;
      this.parked = false;
      wake.resolve();
    }
  }

  nextOf(key) {
    const need = (this.awaited.get(key) ?? 0) + 1;
    this.awaited.set(key, need);
    return () => (this.counts.get(key) ?? 0) >= need;
  }

  async until(ready) {
    if (ready()) return;
    await new Promise((resolve) => {
      this.wake = { ready, resolve };
      this.park();
    });
  }

  async settle(promise) {
    let done = false;
    const settled = promise.finally(() => {
      done = true;
      this.emit('settled');
    });
    await this.until(() => done);
    return settled;
  }

  startQuery() {
    this.counts.clear();
    this.awaited.clear();
  }

  park() {
    this.parked = true;
    for (const resolve of this.quiet.splice(0)) resolve();
  }

  quiescent() {
    if (this.parked) return Promise.resolve();
    return new Promise((resolve) => this.quiet.push(resolve));
  }
}

class Input {
  queue = [];
  pending = null;
  ended = false;
  failure = null;

  push(message) {
    this.queue.push(message);
    this.flush();
  }

  end() {
    this.ended = true;
    this.flush();
  }

  fail(err) {
    this.failure = err;
    this.flush();
  }

  flush() {
    if (!this.pending) return;
    const { resolve, reject } = this.pending;
    if (this.queue.length > 0) {
      this.pending = null;
      resolve({ value: this.queue.shift(), done: false });
    } else if (this.failure) {
      this.pending = null;
      reject(this.failure);
    } else if (this.ended) {
      this.pending = null;
      resolve({ value: undefined, done: true });
    }
  }

  [Symbol.asyncIterator]() {
    return {
      next: () => new Promise((resolve, reject) => {
        this.pending = { resolve, reject };
        this.flush();
      }),
      return: async () => ({ value: undefined, done: true }),
    };
  }
}

function throwingStream() {
  return { [Symbol.asyncIterator]: () => ({ next: () => Promise.reject(new Error('the scenario input stream throws')) }) };
}

function substitute(value, replacements) {
  if (typeof value === 'string' && value.startsWith('$parent:')) return parentVar(value.slice(8));
  if (typeof value === 'string') return value in replacements ? replacements[value] : value;
  if (Array.isArray(value)) return value.map((v) => substitute(v, replacements));
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, substitute(v, replacements)]));
  }
  return value;
}

function parentVar(name) {
  if (process.env[name] === undefined) fatal('$parent:' + name + ' names a variable the parent environment does not hold');
  return process.env[name];
}

function spawnHook(options) {
  const { command, args, cwd, env, signal } = options;
  write('callbacks', {
    callback: 'spawnClaudeCodeProcess',
    input: { command, args, cwd: cwd ?? null, env: Object.keys(env).sort(), signal: signal !== undefined },
  });
  return spawn(command, args, { cwd, env, signal, stdio: ['pipe', 'pipe', 'pipe'] });
}

function userMessage(send) {
  if (typeof send === 'string') {
    return { type: 'user', message: { role: 'user', content: send }, parent_tool_use_id: null };
  }
  if ('item' in send) return send.item;
  const { text, content, ...rest } = send;
  return { type: 'user', message: { role: 'user', content: content ?? text }, parent_tool_use_id: null, ...rest };
}

const runner = new Runner();
const resolvers = new Map();
const sessions = [];

function waitFor(label) {
  if (!label) return Promise.resolve();
  return new Promise((resolve) => {
    const queue = resolvers.get(label) ?? [];
    queue.push(resolve);
    resolvers.set(label, queue);
    runner.emit('wait:' + label);
  });
}

function canUseTool(entries) {
  const used = new Set();
  return async (toolName, input, options) => {
    const { signal, ...rest } = options;
    const recorded = { toolName, input, options: rest };
    const index = entries.findIndex((e, i) => !used.has(i) && (e.tool === undefined || e.tool === toolName));
    if (index < 0) fatal('canUseTool for ' + toolName + ' has no scripted answer left');
    used.add(index);
    const entry = entries[index];
    signal.addEventListener('abort', () => {
      write('callbacks', { callback: 'canUseTool', event: 'abort', input: recorded });
      runner.emit('abort:canUseTool');
    });
    runner.emit('callback:canUseTool');
    await waitFor(entry.wait);
    return answer('canUseTool', recorded, entry, { $input: input });
  };
}

function hook(event, entry) {
  return async (input, toolUseID, { signal }) => {
    const recorded = { input, toolUseID: toolUseID ?? null };
    signal.addEventListener('abort', () => {
      write('callbacks', { callback: event, event: 'abort', input: recorded });
      runner.emit('abort:' + event);
    });
    runner.emit('callback:' + event);
    await waitFor(entry.wait);
    return answer(event, recorded, entry, {});
  };
}

function inOrder(callback, entries, record) {
  let next = 0;
  return async (request, options) => {
    const { signal, ...rest } = options;
    const recorded = record(request, rest);
    if (next >= entries.length) fatal(callback + ' has no scripted answer left');
    const entry = entries[next++];
    signal.addEventListener('abort', () => {
      write('callbacks', { callback, event: 'abort', input: recorded });
      runner.emit('abort:' + callback);
    });
    runner.emit('callback:' + callback);
    await waitFor(entry.wait);
    return answer(callback, recorded, entry, {});
  };
}

function answerMCP(name, spec, msg) {
  if (msg.id === undefined || msg.method === undefined) return null;
  const reply = (result) => ({ jsonrpc: '2.0', id: msg.id, result });
  const fail = (code, message) => ({ jsonrpc: '2.0', id: msg.id, error: { code, message } });
  const params = msg.params ?? {};
  switch (msg.method) {
    case 'initialize':
      return reply({ protocolVersion: params.protocolVersion ?? '2025-06-18', capabilities: { tools: {} }, serverInfo: { name, version: '0.0.0' } });
    case 'ping':
      return reply({});
    case 'tools/list':
      return reply({ tools: spec.tools.map((t) => ({ name: t.name, ...(t.description ? { description: t.description } : {}), inputSchema: t.inputSchema })) });
    case 'tools/call': {
      const tool = spec.tools.find((t) => t.name === params.name);
      return tool ? reply(tool.result) : fail(-32602, 'the fake MCP server ' + name + ' has no tool ' + JSON.stringify(params.name));
    }
    default:
      return fail(-32601, 'the fake MCP server ' + name + ' does not serve ' + msg.method);
  }
}

function createdServer(name, spec) {
  const kinds = { string: () => zod.z.string(), number: () => zod.z.number(), boolean: () => zod.z.boolean() };
  const shape = (schema) => Object.fromEntries(Object.entries(schema.properties ?? {}).map(([key, p]) => {
    const kind = kinds[p.type]();
    return [key, (schema.required ?? []).includes(key) ? kind : kind.optional()];
  }));
  const handler = (t) => async () => {
    if (t.throw !== undefined) throw new Error(t.throw);
    return t.result;
  };
  return sdk.createSdkMcpServer({ name, tools: spec.tools.map((t) => sdk.tool(t.name, t.description ?? '', shape(t.inputSchema), handler(t))) });
}

function sdkServer(name, spec) {
  if (spec.createSdkMcpServer) return createdServer(name, spec);
  const instance = {
    async connect(transport) {
      transport.onmessage = async (msg) => {
        await waitFor(spec.wait?.[msg.method]);
        const reply = answerMCP(name, spec, msg);
        if (reply) await transport.send(reply);
        if (msg.method !== undefined) runner.emit('mcp:' + name + '/' + msg.method);
      };
      await transport.start?.();
    },
    async close() {},
  };
  return { type: 'sdk', name, instance };
}

function answer(callback, input, entry, replacements) {
  if (entry.answer && typeof entry.answer === 'object' && 'throw' in entry.answer) {
    write('callbacks', { callback, input, answer: entry.answer });
    throw new Error(entry.answer.throw);
  }
  if (entry.answer && typeof entry.answer === 'object' && entry.answer.undefined === true) {
    write('callbacks', { callback, input, answer: entry.answer });
    return undefined;
  }
  const value = substitute(entry.answer ?? null, replacements);
  write('callbacks', { callback, input, answer: value });
  return value;
}

function replacements() {
  return Object.fromEntries([
    ...sessions.map((id, i) => ['$session:' + i, id]),
    ...Object.entries(run.mcpServers ?? {}).map(([name, config]) => ['$mcp:' + name, config]),
    ...Object.entries(scenario.mcp ?? {}).filter(([, s]) => s.transport === 'sdk').map(([name, s]) => ['$mcp:' + name, sdkServer(name, s)]),
  ]);
}

function options(spec) {
  const opts = substitute(spec.options ?? {}, replacements());
  opts.pathToClaudeCodeExecutable = run.executable;
  if (opts.cwd === undefined && spec.entry !== 'prewarm') opts.cwd = run.cwd;
  if (opts.env !== undefined) {
    const dropped = run.isolation.filter((name) => opts.env[name] !== process.env[name]);
    if (dropped.length > 0) fatal('an env option keeps the run isolated: give ' + dropped.map((n) => n + ' as "$parent:' + n + '"').join(', '));
  }
  if (opts.spawnClaudeCodeProcess === true) opts.spawnClaudeCodeProcess = spawnHook;
  const callbacks = scenario.callbacks ?? {};
  if (callbacks.canUseTool) opts.canUseTool = canUseTool(callbacks.canUseTool);
  if (callbacks.hooks) {
    opts.hooks = Object.fromEntries(Object.entries(callbacks.hooks).map(([event, entries]) => [
      event,
      entries.map((e) => ({ ...(e.matcher === undefined ? {} : { matcher: e.matcher }), ...(e.timeout === undefined ? {} : { timeout: e.timeout }), ...(e.onFailure === undefined ? {} : { onFailure: e.onFailure }), hooks: [hook(event, e)] })),
    ]));
  }
  if (callbacks.onElicitation) opts.onElicitation = inOrder('onElicitation', callbacks.onElicitation, (request, options) => ({ request, options }));
  if (callbacks.onUserDialog) opts.onUserDialog = inOrder('onUserDialog', callbacks.onUserDialog, (request, options) => ({ request, options }));
  if (callbacks.stderr) opts.stderr = (data) => write('callbacks', { callback: 'stderr', input: data });
  if (spec.aborted || (spec.steps ?? []).some((s) => s.end === 'abort')) opts.abortController = new AbortController();
  if (spec.aborted) opts.abortController.abort();
  return opts;
}

function killCLI(signal) {
  const started = readdirSync(run.processes).filter((name) => /^\d+$/.test(name) && existsSync(join(run.processes, name, 'pids')));
  if (started.length === 0) return;
  const last = started.map(Number).sort((a, b) => a - b).at(-1);
  process.kill(Number(readFileSync(join(run.processes, String(last), 'pids'), 'utf8').trim()), signal);
}

async function readMessages(q, state) {
  try {
    for (;;) {
      await runner.quiescent();
      while (state.paused) {
        await new Promise((resolve) => (state.resume = resolve));
        await runner.quiescent();
      }
      if (state.returning) {
        await q.return();
        break;
      }
      const { value, done } = await q.next();
      if (done) break;
      write('yielded', value);
      if (state.session === undefined && typeof value?.session_id === 'string') state.session = value.session_id;
      if (value?.type === 'system' && value.subtype === 'task_started' && !state.tasks.includes(value.task_id)) state.tasks.push(value.task_id);
      runner.emit('message:' + value.type);
      if (value.subtype !== undefined) runner.emit('message:' + value.type + '/' + value.subtype);
      if (value.type === 'result') runner.emit('result');
    }
    runner.emit('end');
  } catch (err) {
    write('errors', errorData('query', err));
    runner.emit('error');
  }
}

async function runQuery(spec, index) {
  runner.startQuery();
  const steps = spec.steps ?? [];
  const opts = options(spec);
  const input = new Input();
  let q;
  let rest = steps;
  const prompt = spec.prompt === 'string' ? steps[0].send : input;
  if (spec.prompt === 'string') rest = steps.slice(1);
  let claimed = null;
  let warm;
  const claimSpare = () => {
    try {
      q = warm.claim({ prompt, options: { ...spec.claim, cwd: spec.claim.cwd === undefined ? run.cwd : join(dirname(run.cwd), spec.claim.cwd) } });
    } catch (err) {
      write('calls', { call: 'claim', threw: true });
      write('errors', errorData('claim', err));
    }
  };
  if (spec.entry === 'startup' || spec.entry === 'prewarm') {
    const params = { options: opts };
    if (spec.startupTimeout !== undefined) params.initializeTimeoutMs = spec.startupTimeout;
    try {
      warm = await runner.settle(spec.entry === 'startup' ? sdk.startup(params) : sdk.prewarm(params));
    } catch (err) {
      write('errors', errorData(spec.entry, err));
      return;
    }
    if (spec.entry === 'startup') {
      q = warm.query(prompt);
    } else {
      warm.exited.then(() => runner.emit('spare:exited'));
      claimed = warm.claimed.then(
        (result) => write('calls', { call: 'claimed', result }),
        (err) => {
          write('calls', { call: 'claimed', threw: true });
          write('errors', errorData('claimed', err));
        },
      );
      if (!steps.some((s) => 'spare' in s)) claimSpare();
    }
  } else {
    try {
      q = sdk.query({ prompt, options: opts });
    } catch (err) {
      write('errors', errorData('options', err));
      return;
    }
  }
  const state = { paused: false, returning: false, resume: null, session: undefined, tasks: [] };
  let reading = q === undefined ? null : readMessages(q, state);
  const calls = new Map();
  for (const step of rest) {
    if ('send' in step) {
      input.push(userMessage(step.send));
    } else if ('await' in step) {
      const kind = step.await;
      if (kind.startsWith('call:')) {
        await runner.settle(calls.get(kind.slice(5))).catch(() => {});
      } else {
        await runner.until(runner.nextOf(kind));
      }
    } else if ('call' in step) {
      const args = substitute(step.args ?? [], { ...replacements(), ...Object.fromEntries(state.tasks.map((id, i) => ['$task:' + i, id])), $throws: throwingStream() });
      const pending = Promise.resolve().then(() => q[step.call](...args)).then(
        (result) => write('calls', { call: step.call, result: result ?? null }),
        (err) => {
          write('calls', { call: step.call, threw: true });
          write('errors', errorData('call:' + step.call, err));
        },
      );
      if (step.as) calls.set(step.as, pending);
      else await runner.settle(pending);
    } else if ('resolve' in step) {
      await runner.until(runner.nextOf('wait:' + step.resolve));
      resolvers.get(step.resolve).shift()();
    } else if ('release' in step) {
      const released = await runner.settle(fetch(run.api + '/control', { method: 'POST', body: JSON.stringify({ release: step.release }) }));
      if (!released.ok) fatal('the fake API refused release ' + step.release + ': ' + released.status);
    } else if ('pause' in step) {
      state.paused = true;
    } else if ('resume' in step) {
      state.paused = false;
      state.resume?.();
    } else if ('spare' in step) {
      if (step.spare === 'close') {
        warm.close();
      } else {
        const before = q;
        claimSpare();
        if (before === undefined && q !== undefined) reading = readMessages(q, state);
      }
    } else if ('kill' in step) {
      killCLI(step.kill);
    } else if ('end' in step) {
      switch (step.end) {
        case 'input': input.end(); break;
        case 'throw': input.fail(new Error('the scenario input stream throws')); break;
        case 'close': q.close(); break;
        case 'abort': opts.abortController.abort(); break;
        case 'return': state.returning = true; break;
        default: fatal('unknown end ' + step.end);
      }
    } else {
      fatal('unknown step ' + JSON.stringify(step));
    }
  }
  runner.park();
  await reading;
  await Promise.allSettled([...calls.values(), claimed]);
  sessions[index] = state.session;
}

for (const [index, spec] of (scenario.queries ?? []).entries()) {
  await runQuery(spec, index);
}
