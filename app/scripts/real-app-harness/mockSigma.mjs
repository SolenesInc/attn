#!/usr/bin/env node

// A Sigma app-server for scenarios: `sigma serve` speaking attn-app-server-v2 on
// $SIGMA_HOME/sigma.sock (internal/harness/internal/sigma/cli.go). Each submit
// plays the next run of the fixture in the conversation's cwd: Sigma's own
// recorded timeline changes, sent one at a time as each watcher acknowledges
// the last, as Sigma folds what changes while a watcher falls behind.

import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const MOCK_SIGMA_CONFIG = '.attn-mock-sigma.json';
export const MOCK_SIGMA_EXECUTABLE = fileURLToPath(import.meta.url);
export const MOCK_SIGMA_PID = 'mock-sigma.pid';
export const MOCK_SIGMA_MODEL = { provider: 'anthropic', id: 'claude-opus-5-5', efforts: ['low', 'medium', 'high'] };

// Sigma's timeline/rows default page (packages/protocol, timeline/rows).
const ROWS_LIMIT = 40;

// A run's recorded changes, by Sigma's TimelineRow ops; a hold stops the run
// before change `at` until the scenario writes releaseFile(cwd, at).
export function writeMockSigmaFixture(cwd, { runs, holds = [], history = [] }) {
  fs.mkdirSync(cwd, { recursive: true });
  const configPath = path.join(cwd, MOCK_SIGMA_CONFIG);
  fs.writeFileSync(configPath, `${JSON.stringify({ version: 1, runs, holds, history })}\n`, 'utf8');
  return configPath;
}

export function releaseFile(cwd, at) {
  return path.join(cwd, `.attn-mock-sigma.release.${at}`);
}

export function releaseMockSigma(cwd, at) {
  fs.writeFileSync(releaseFile(cwd, at), '', 'utf8');
}

export function recordedRuns(file) {
  return JSON.parse(fs.readFileSync(file, 'utf8')).runs;
}

function readFixture(cwd) {
  try {
    return JSON.parse(fs.readFileSync(path.join(cwd, MOCK_SIGMA_CONFIG), 'utf8'));
  } catch {
    return { runs: [], holds: [], history: [] };
  }
}

function waitForFile(file) {
  if (fs.existsSync(file)) return Promise.resolve();
  return new Promise((resolve) => {
    const watcher = fs.watch(path.dirname(file), () => {
      if (fs.existsSync(file)) {
        watcher.close();
        resolve();
      }
    });
    if (fs.existsSync(file)) {
      watcher.close();
      resolve();
    }
  });
}

function container(root, pathParts) {
  let at = root;
  for (const part of pathParts.slice(0, -1)) at = at[part];
  return [at, pathParts[pathParts.length - 1]];
}

function applyOp(root, op) {
  const [kind, where] = op;
  if (kind === 's') {
    const [at, key] = container(root, where);
    at[key] = structuredClone(op[2]);
  } else if (kind === 'd') {
    const [at, key] = container(root, where);
    if (Array.isArray(at)) at.splice(key, 1);
    else delete at[key];
  } else if (kind === 'a') {
    const [at, key] = container(root, where);
    at[key] = `${at[key] ?? ''}${op[2]}`;
  } else if (kind === 'p') {
    let list = root;
    for (const part of where) list = list[part];
    list.splice(op[2], op[3], ...structuredClone(op[4]));
  }
}

function shifted(op, offset) {
  const [kind, where] = op;
  const moved = where[0] === 'rows' && where.length >= 2 ? ['rows', where[1] + offset, ...where.slice(2)] : where;
  const out = [kind, moved, ...op.slice(2)];
  if (kind === 'p' && where.length === 1 && where[0] === 'rows') out[2] = op[2] + offset;
  return out;
}

class Conversation {
  constructor(params) {
    this.id = params.id;
    this.cwd = params.cwd || '';
    this.provider = params.provider || MOCK_SIGMA_MODEL.provider;
    this.model = params.model || MOCK_SIGMA_MODEL.id;
    this.effort = params.effort || '';
    this.status = 'idle';
    this.ended = undefined;
    this.requests = new Map();
    this.played = 0;
    this.calls = new Map();
    this.watchers = new Set();
    this.drained = [];
    this.fixture = readFixture(this.cwd);
    this.history = this.fixture.history ?? [];
    const first = this.fixture.runs[0]?.first;
    const state = { status: 'idle', model: { provider: this.provider, model: this.model }, cwd: this.cwd, auto: false, approvals: [], inbox: [], jobs: [], tokens: 0, ...first?.state };
    state.cwd = this.cwd;
    this.timeline = { conversation: this.id, rows: structuredClone(first?.rows ?? []), state };
    if (this.history.length) this.timeline.before = this.history[this.history.length - 1].entry;
    this.keepCalls();
  }

  summary() {
    return { id: this.id, cwd: this.cwd, provider: this.provider, model: this.model, effort: this.effort || undefined, status: this.status, ended: this.ended };
  }

  keepCalls() {
    for (const row of this.timeline.rows) {
      if (row._tag === 'call' || row._tag === 'reasoning') this.calls.set(row.id ?? `${row.entry}`, structuredClone(row));
    }
  }

  change(ops) {
    for (const op of ops) applyOp(this.timeline, op);
    this.keepCalls();
    for (const watcher of this.watchers) watcher.push(ops);
  }

  settled() {
    if ([...this.watchers].every((w) => !w.awaiting)) return Promise.resolve();
    return new Promise((resolve) => this.drained.push(resolve));
  }

  acked() {
    if ([...this.watchers].every((w) => !w.awaiting)) {
      for (const resolve of this.drained.splice(0)) resolve();
    }
  }

  rows({ from, to, limit, work }) {
    if (work) {
      const calls = [...this.calls.values()].filter((row) => row.entry >= from && row.entry <= to);
      return { rows: calls.sort((a, b) => a.entry - b.entry) };
    }
    const upTo = this.history.filter((row) => to === undefined || row.entry <= to);
    const page = upTo.slice(-Math.max(1, limit ?? ROWS_LIMIT));
    const answer = { rows: page };
    const before = upTo[upTo.length - page.length - 1];
    if (before) answer.before = before.entry;
    return answer;
  }
}

class Server {
  constructor(home) {
    this.home = home;
    this.conversations = new Map();
    this.statusWatchers = new Set();
  }

  conversation(id) {
    const conversation = this.conversations.get(id);
    if (!conversation) throw new Error('NoSuchConversation');
    return conversation;
  }

  status(conversation, status, ended) {
    conversation.status = status;
    if (ended) conversation.ended = ended;
    const item = { _tag: 'tree', conversation: conversation.id, status, ...(ended ? { ended } : {}) };
    for (const { peer, id } of this.statusWatchers) peer.chunk(id, [item]);
  }

  async play(conversation) {
    const run = conversation.fixture.runs[conversation.played];
    if (!run) return;
    conversation.played += 1;
    const offset = conversation.timeline.rows.length - (run.first?.rows?.length ?? 0);
    this.status(conversation, 'working');
    for (const [at, ops] of run.changes.entries()) {
      if ((conversation.fixture.holds ?? []).includes(at)) await waitForFile(releaseFile(conversation.cwd, at));
      conversation.change(ops.map((op) => shifted(op, offset)));
      await conversation.settled();
    }
    const said = [...conversation.timeline.rows].reverse().find((row) => row._tag === 'assistant')?.text ?? '';
    this.status(conversation, 'idle', { outcome: 'answered', said });
  }

  handle(peer, id, method, params = {}) {
    switch (method) {
      case 'initialize':
        return { version: 'mock', protocol: 2 };
      case 'models/list':
        return [{ provider: MOCK_SIGMA_MODEL.provider, models: [{ id: MOCK_SIGMA_MODEL.id, name: 'Claude Opus 5.5', description: 'The mock Sigma model', efforts: MOCK_SIGMA_MODEL.efforts }] }];
      case 'providers/list':
        return [{ id: MOCK_SIGMA_MODEL.provider, driver: MOCK_SIGMA_MODEL.provider, signIn: [], health: { status: 'ready', checkedAt: 0 } }];
      case 'conversation/start':
      case 'conversation/open': {
        const conversation = this.conversations.get(params.id) ?? new Conversation(params);
        this.conversations.set(conversation.id, conversation);
        return conversation.summary();
      }
      case 'conversation/list':
        return [...this.conversations.values()].map((c) => ({ id: c.id, ended: c.ended }));
      case 'conversation/submit': {
        const conversation = this.conversation(params.conversation);
        if (!conversation.requests.has(params.requestId)) {
          conversation.requests.set(params.requestId, conversation.requests.size + 1);
          void this.play(conversation);
        }
        return { submission: conversation.requests.get(params.requestId), requestId: params.requestId, status: 'placed' };
      }
      case 'conversation/interrupt':
        return { withdrawn: [] };
      case 'conversation/compact':
        return { outcome: 'nothing_to_compact' };
      case 'mcp/register':
        peer.chunk(id, [{ name: params.name }]);
        return undefined;
      case 'status/watch': {
        this.statusWatchers.add({ peer, id });
        const trees = [...this.conversations.values()].filter((c) => c.status !== 'idle').map((c) => ({ _tag: 'tree', conversation: c.id, status: c.status }));
        peer.chunk(id, [{ _tag: 'trees', trees, shown: [] }]);
        return undefined;
      }
      case 'conversation/watch':
        this.conversation(params.conversation);
        peer.chunk(id, [{ _tag: 'view', view: { conversation: { id: 1 }, entries: [], docs: {} } }]);
        return undefined;
      case 'conversation/entries':
        return { entries: [] };
      case 'timeline/watch': {
        const conversation = this.conversation(params.conversation);
        const watcher = {
          peer, id, awaiting: true, pending: [],
          push(ops) {
            if (this.awaiting) this.pending.push(...ops);
            else this.send([{ _tag: 'change', ops }]);
          },
          send(items) {
            this.awaiting = true;
            peer.chunk(id, items);
          },
          ack() {
            this.awaiting = false;
            if (this.pending.length) this.send([{ _tag: 'change', ops: this.pending.splice(0) }]);
            conversation.acked();
          },
          end() {
            conversation.watchers.delete(this);
            conversation.acked();
          },
        };
        conversation.watchers.add(watcher);
        peer.timelines.set(id, watcher);
        peer.chunk(id, [{ _tag: 'timeline', timeline: structuredClone(conversation.timeline) }]);
        return undefined;
      }
      case 'timeline/rows':
        return this.conversation(params.conversation).rows(params);
      default:
        throw new Error('UnknownMethod');
    }
  }

  connect(socket) {
    const peer = {
      timelines: new Map(),
      send: (message) => socket.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`),
      chunk: (id, result) => peer.send({ chunk: true, id, result }),
    };
    let buffer = '';
    socket.setEncoding('utf8');
    socket.on('data', (data) => {
      buffer += data;
      let at;
      while ((at = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, at);
        buffer = buffer.slice(at + 1);
        if (line.trim()) this.frame(peer, JSON.parse(line));
      }
    });
    const gone = () => {
      for (const watcher of peer.timelines.values()) watcher.end();
      for (const watch of this.statusWatchers) if (watch.peer === peer) this.statusWatchers.delete(watch);
    };
    socket.on('close', gone);
    socket.on('error', gone);
  }

  frame(peer, frame) {
    if (frame.id === undefined || frame.id === null) {
      const requestId = frame.params?.requestId;
      if (frame.method === '@effect/rpc/Ack') peer.timelines.get(requestId)?.ack();
      if (frame.method === '@effect/rpc/Interrupt') {
        peer.timelines.get(requestId)?.end();
        peer.timelines.delete(requestId);
      }
      return;
    }
    try {
      const result = this.handle(peer, frame.id, frame.method, frame.params ?? {});
      if (result !== undefined) peer.send({ id: frame.id, result });
    } catch (error) {
      const tag = String(error?.message || error);
      peer.send({ id: frame.id, error: { _tag: 'Cause', code: 0, message: tag, data: [{ _tag: 'Fail', error: { _tag: tag } }] } });
    }
  }
}

function serve() {
  const home = String(process.env.SIGMA_HOME || '').trim();
  if (!home) {
    console.error('mock sigma serve: SIGMA_HOME is not set; the mock never serves a real home');
    process.exit(1);
  }
  fs.mkdirSync(home, { recursive: true });
  const socketPath = path.join(home, 'sigma.sock');
  const probe = net.connect(socketPath);
  probe.on('connect', () => {
    console.error(`mock sigma serve: a server already answers on ${socketPath}; the mock never takes over a live home`);
    process.exit(1);
  });
  probe.on('error', () => {
    fs.rmSync(socketPath, { force: true });
    const server = new Server(home);
    const listener = net.createServer((socket) => server.connect(socket));
    listener.listen(socketPath, () => fs.writeFileSync(path.join(home, MOCK_SIGMA_PID), `${process.pid}\n`));
    stopWith(listener, socketPath);
  });
}

function stopWith(listener, socketPath) {
  const stop = () => {
    listener.close();
    fs.rmSync(socketPath, { force: true });
    process.exit(0);
  };
  process.on('SIGTERM', stop);
  process.on('SIGINT', stop);
  process.on('SIGHUP', stop);
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === MOCK_SIGMA_EXECUTABLE) {
  const [command] = process.argv.slice(2);
  if (command === 'serve') serve();
  else if (command === '--version' || command === 'version') console.log('sigma mock');
  else {
    console.error(`mock sigma: unknown command ${command ?? ''}`);
    process.exit(2);
  }
}
