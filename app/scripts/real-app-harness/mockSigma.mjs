#!/usr/bin/env node

// A Sigma app-server for scenarios: `sigma serve` speaking attn-app-server-v2 on
// $SIGMA_HOME/sigma.sock (internal/harness/internal/sigma/cli.go). Each submit
// plays the next run of the fixture in the conversation's cwd: Sigma's own
// recorded timeline changes, sent one at a time as each watcher acknowledges
// the last, as Sigma folds what changes while a watcher falls behind.

import crypto from 'node:crypto';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const MOCK_SIGMA_CONFIG = '.attn-mock-sigma.json';
export const MOCK_SIGMA_EXECUTABLE = fileURLToPath(import.meta.url);
export const MOCK_SIGMA_PID = 'mock-sigma.pid';
export const MOCK_SIGMA_MODEL = { provider: 'anthropic', id: 'claude-opus-5-5', name: 'Claude Opus 5.5', efforts: ['low', 'medium', 'high'] };
export const MOCK_SIGMA_OTHER_MODEL = { provider: 'anthropic', id: 'claude-fable-5-2', name: 'Claude Fable 5.2', efforts: ['low', 'medium', 'high'] };
export const MOCK_SIGMA_ANSWERS = '.attn-mock-sigma.answers.jsonl';
export const MOCK_SIGMA_ACCOUNTS = '.attn-mock-sigma.accounts.json';
// The code a mock provider's terminal sign-in takes, as a provider's page would show it.
export const MOCK_SIGMA_SIGN_IN_CODE = 'mock-sign-in-code';

// The providers the mock lists in place of its one ready provider, written into its home
// (SIGMA_HOME) before it serves: [{id, name, status, account, canInstall}], each offering the
// mock's models. A provider signs in in a terminal: `mockSigma.mjs login` asks for
// MOCK_SIGMA_SIGN_IN_CODE and exits 0 when given it. A `not_installed` provider with canInstall
// downloads until releaseMockSigmaInstall, and then reads `signed_out`.
export function writeMockSigmaAccounts(sigmaHome, providers) {
  fs.mkdirSync(sigmaHome, { recursive: true });
  fs.writeFileSync(path.join(sigmaHome, MOCK_SIGMA_ACCOUNTS), `${JSON.stringify(providers)}\n`, 'utf8');
}

function installReleaseFile(sigmaHome, provider) {
  return path.join(sigmaHome, `.attn-mock-sigma.install.${provider}`);
}

export function releaseMockSigmaInstall(sigmaHome, provider) {
  fs.writeFileSync(installReleaseFile(sigmaHome, provider), '', 'utf8');
}

// Sigma's timeline/rows default page (packages/protocol, timeline/rows).
const ROWS_LIMIT = 40;

// A run's recorded changes, by Sigma's TimelineRow ops; a hold stops the run
// before change `at` until the scenario writes releaseFile(cwd, at). A run's
// `asks` ([{at, name, subject}]) make it wait before change `at` for a
// person's approval/resolve, which the mock appends to MOCK_SIGMA_ANSWERS.
// conversation/background moves each command call a row shows running to a job
// in state.jobs and ends the hold the run waits at, as the command no longer
// holds the run. job/stop and the interrupt of an idle conversation take jobs
// out of state.jobs and mark their calls' rows stopped; the mock adds no report
// row for them. That interrupt leaves a worker, a job of kind agent by sigma. A job a fixture lists as `by: 'agy'` refuses job/stop, as agy
// stops only all of a conversation's jobs at once.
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

export function mockSigmaAnswers(cwd) {
  const file = path.join(cwd, MOCK_SIGMA_ANSWERS);
  if (!fs.existsSync(file)) return [];
  return fs.readFileSync(file, 'utf8').split('\n').filter(Boolean).map((line) => JSON.parse(line));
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

function waitForFile(file, signal) {
  if (fs.existsSync(file) || signal.aborted) return Promise.resolve();
  return new Promise((resolve) => {
    const done = () => {
      watcher.close();
      signal.removeEventListener('abort', done);
      resolve();
    };
    const watcher = fs.watch(path.dirname(file), () => {
      if (fs.existsSync(file)) done();
    });
    signal.addEventListener('abort', done);
    if (fs.existsSync(file)) done();
  });
}

function refusal(tag, message) {
  return Object.assign(new Error(message), { tag });
}

function waitForAnswer(conversation, approval, signal) {
  if (signal.aborted) return Promise.resolve();
  return new Promise((resolve) => {
    const done = () => {
      signal.removeEventListener('abort', done);
      resolve();
    };
    conversation.asking.set(approval, done);
    signal.addEventListener('abort', done);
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
    this.waiting = [];
    this.asking = new Map();
    this.answered = new Set();
    this.run = undefined;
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
    this.endedJobs = new Map();
    this.jobsStarted = Math.max(0, ...state.jobs.map((job) => Number(job.id) || 0));
    this.moved = undefined;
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
    this.stateWatchers = new Set();
    this.signIns = new Map();
    this.installs = new Map();
    this.downloads = new Map();
    this.providers = readAccounts(home);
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
    const stop = new AbortController();
    conversation.run = stop;
    const offset = conversation.timeline.rows.length - (run.first?.rows?.length ?? 0);
    this.status(conversation, 'working');
    for (const [at, ops] of run.changes.entries()) {
      if ((conversation.fixture.holds ?? []).includes(at)) {
        const moved = new Promise((resolve) => {
          conversation.moved = resolve;
        });
        await Promise.race([waitForFile(releaseFile(conversation.cwd, at), stop.signal), moved]);
        conversation.moved = undefined;
      }
      for (const ask of (run.asks ?? []).filter((a) => a.at === at)) await this.ask(conversation, ask, stop.signal);
      if (stop.signal.aborted) return;
      conversation.change(ops.map((op) => shifted(op, offset)));
      await conversation.settled();
    }
    if (stop.signal.aborted) return;
    conversation.run = undefined;
    const said = [...conversation.timeline.rows].reverse().find((row) => row._tag === 'assistant')?.text ?? '';
    this.status(conversation, 'idle', { outcome: 'answered', said });
    if (conversation.waiting.length) {
      conversation.waiting = [];
      conversation.change([['s', ['state', 'inbox'], []]]);
      void this.play(conversation);
    }
  }

  async ask(conversation, { name, subject }, signal) {
    const approval = `approval-${conversation.asking.size + conversation.answered.size + 1}`;
    conversation.change([['s', ['state', 'approvals'], [{ approval, name, subject }]], ['s', ['state', 'status'], 'waiting']]);
    this.status(conversation, 'waiting');
    await waitForAnswer(conversation, approval, signal);
    if (signal.aborted) return;
    conversation.change([['s', ['state', 'approvals'], []], ['s', ['state', 'status'], 'working']]);
    this.status(conversation, 'working');
  }

  resolve(conversation, { approval, allow, author }) {
    const waiting = conversation.asking.get(approval);
    if (!waiting) {
      if (conversation.answered.has(approval)) return { accepted: false };
      throw new Error('NoSuchApproval');
    }
    conversation.asking.delete(approval);
    conversation.answered.add(approval);
    fs.appendFileSync(path.join(conversation.cwd, MOCK_SIGMA_ANSWERS), `${JSON.stringify({ approval, allow, author: author?.name })}\n`, 'utf8');
    waiting();
    return { accepted: true };
  }

  interrupt(conversation, { author, requestId }) {
    const withdrawn = conversation.waiting.splice(0);
    const entry = Math.max(0, ...conversation.timeline.rows.map((row) => row.entry ?? 0)) + 1;
    const stopped = { _tag: 'notice', id: `e${entry}`, entry, event: 'interrupted', author, text: `${author.name} interrupted`, ...(requestId ? { requestId } : {}), withdrawn };
    const rows = [stopped];
    const hosted = conversation.timeline.state.jobs.filter((job) => !(job.kind === 'agent' && job.by === 'sigma'));
    const jobs = conversation.run ? [] : this.endJobs(conversation, hosted);
    if (conversation.run) {
      conversation.run.abort();
      conversation.run = undefined;
      conversation.asking.clear();
      rows.push({ _tag: 'end', id: `e${entry + 1}`, entry: entry + 1, outcome: 'interrupted' });
    }
    conversation.change([
      ...jobs,
      ['p', ['rows'], conversation.timeline.rows.length, 0, rows],
      ['s', ['state', 'status'], 'idle'],
      ['s', ['state', 'approvals'], []],
      ['s', ['state', 'inbox'], []],
    ]);
    if (rows.length > 1) this.status(conversation, 'idle', { outcome: 'interrupted' });
    return { withdrawn };
  }

  // The ops that end `jobs` as stopped: out of state.jobs, each call's row marked.
  endJobs(conversation, jobs) {
    const ending = new Set(jobs.map((job) => job.id));
    const calls = new Set(jobs.map((job) => job.call));
    for (const id of ending) conversation.endedJobs.set(id, 'stopped');
    const marked = conversation.timeline.rows.flatMap((row, at) => (row._tag === 'call' && calls.has(row.id) ? [['s', ['rows', at, 'background'], 'stopped']] : []));
    if (!ending.size) return [];
    return [...marked, ['s', ['state', 'jobs'], conversation.timeline.state.jobs.filter((job) => !ending.has(job.id))]];
  }

  background(conversation, { author }) {
    const moved = [];
    const held = [];
    const ops = [];
    const jobs = [...conversation.timeline.state.jobs];
    conversation.timeline.rows.forEach((row, at) => {
      if (row._tag !== 'call' || row.status !== 'running') return;
      if (row.kind !== 'execute') {
        held.push({ call: row.id, reason: `the ${row.name} call runs nothing that can be moved to the background` });
        return;
      }
      conversation.jobsStarted += 1;
      const job = `${conversation.jobsStarted}`;
      jobs.push({ id: job, by: 'sigma', kind: 'command', title: row.subject ?? row.name, call: row.id });
      const output = { text: `Moved to the background by ${author.name} as job ${job}; the command is still running.` };
      ops.push(['s', ['rows', at], { ...row, status: 'done', background: 'working', output }]);
      moved.push({ call: row.id, job });
    });
    if (moved.length) {
      conversation.change([...ops, ['s', ['state', 'jobs'], jobs]]);
      conversation.moved?.();
    }
    return { moved, held };
  }

  stopJob(conversation, { job }) {
    const found = conversation.timeline.state.jobs.find((held) => held.id === job);
    const ended = conversation.endedJobs.get(job);
    if (ended) throw refusal('JobEnded', `job ${job} already ended: ${ended}`);
    if (!found) throw refusal('NoSuchJob', `conversation ${conversation.id} has no job ${job}`);
    if (found.by === 'agy') throw refusal('CannotStopOneJob', "agy cannot stop one job alone, only all of a conversation's jobs at once: interrupt the conversation while it is idle to stop them all");
    conversation.change(this.endJobs(conversation, [found]));
    return null;
  }

  continueRun(conversation) {
    if (conversation.status !== 'idle') throw new Error('ConversationBusy');
    if (!conversation.ended || conversation.ended.outcome === 'answered') throw new Error('NothingToContinue');
    void this.play(conversation);
    return { submission: conversation.requests.size + 1 };
  }

  selectModel(conversation, { provider, model, effort }) {
    const known = this.providers.some((p) => p.id === provider) && [MOCK_SIGMA_MODEL, MOCK_SIGMA_OTHER_MODEL].find((m) => !model || m.id === model);
    if (!known) throw new Error('UnknownModel');
    conversation.provider = provider;
    conversation.model = model || MOCK_SIGMA_MODEL.id;
    conversation.effort = effort ?? '';
    conversation.change([['s', ['state', 'model'], { provider, model: conversation.model, ...(effort ? { effort } : {}) }]]);
  }

  changed(topic, states, state) {
    states.set(state.provider, state);
    for (const watch of this.stateWatchers) if (watch.topic === topic) watch.peer.chunk(watch.id, [state]);
    return state;
  }

  signInChanged(state) {
    return this.changed('auth', this.signIns, state);
  }

  installChanged(state) {
    return this.changed('install', this.installs, state);
  }

  watchStates(peer, id, topic, states) {
    this.stateWatchers.add({ peer, id, topic });
    if (states.size) peer.chunk(id, [...states.values()]);
  }

  async download(provider, install) {
    const stop = new AbortController();
    this.downloads.set(install, stop);
    await waitForFile(installReleaseFile(this.home, provider.id), stop.signal);
    this.downloads.delete(install);
    if (stop.signal.aborted) return;
    provider.status = 'signed_out';
    this.installChanged({ provider: provider.id, install, phase: 'succeeded' });
  }

  handle(peer, id, method, params = {}) {
    switch (method) {
      case 'initialize':
        return { version: 'mock', protocol: 9 };
      case 'models/list':
        return this.providers.map((p) => ({ provider: p.id, models: [
          { id: MOCK_SIGMA_MODEL.id, name: MOCK_SIGMA_MODEL.name, description: 'The mock Sigma model', efforts: MOCK_SIGMA_MODEL.efforts },
          { id: MOCK_SIGMA_OTHER_MODEL.id, name: MOCK_SIGMA_OTHER_MODEL.name, description: 'The mock Sigma model to switch to', efforts: MOCK_SIGMA_OTHER_MODEL.efforts },
        ] }));
      case 'providers/list':
        return this.providers.map((p) => ({
          id: p.id, name: p.name, driver: p.id, signIn: ['terminal'],
          health: {
            status: p.status, checkedAt: 0,
            ...(p.status === 'ready' && p.account ? { account: p.account } : {}),
            ...(p.status === 'not_installed' && p.canInstall ? { canInstall: true } : {}),
          },
        }));
      case 'auth/watch':
        this.watchStates(peer, id, 'auth', this.signIns);
        return undefined;
      case 'install/watch':
        this.watchStates(peer, id, 'install', this.installs);
        return undefined;
      case 'install/start': {
        const provider = this.providers.find((p) => p.id === params.provider);
        if (!provider) throw new Error('UnknownProvider');
        const running = this.installs.get(provider.id);
        if (running && !installEnded(running)) return running;
        const install = crypto.randomUUID();
        if (provider.status !== 'not_installed') return this.installChanged({ provider: provider.id, install, phase: 'succeeded' });
        const started = this.installChanged({ provider: provider.id, install, phase: 'downloading' });
        void this.download(provider, install);
        return started;
      }
      case 'install/cancel': {
        const running = this.installs.get(params.provider);
        if (!running || installEnded(running)) return { accepted: false };
        this.downloads.get(running.install)?.abort();
        this.installChanged({ provider: running.provider, install: running.install, phase: 'cancelled' });
        return { accepted: true };
      }
      case 'auth/start': {
        const provider = this.providers.find((p) => p.id === params.provider);
        if (!provider) throw new Error('UnknownProvider');
        if (provider.status === 'not_installed') throw new Error('CannotSignIn');
        const running = this.signIns.get(provider.id);
        if (running && !signInEnded(running)) return running;
        const flow = crypto.randomUUID();
        const started = this.signInChanged({ provider: provider.id, flow, phase: 'starting' });
        setImmediate(() => this.signInChanged({
          provider: provider.id, flow, phase: 'waiting',
          interaction: { _tag: 'terminal', command: [process.execPath, MOCK_SIGMA_EXECUTABLE, 'login'], env: {} },
        }));
        return started;
      }
      case 'auth/respond':
      case 'auth/cancel': {
        const running = this.signIns.get(params.provider);
        if (!running || running.flow !== params.flow || signInEnded(running)) return { accepted: false };
        const provider = this.providers.find((p) => p.id === params.provider);
        const signedIn = method === 'auth/respond' && params.response?._tag === 'terminal_exited' && params.response.success;
        if (signedIn) provider.status = 'ready';
        this.signInChanged({
          provider: provider.id, flow: running.flow,
          phase: method === 'auth/cancel' ? 'cancelled' : signedIn ? 'succeeded' : 'failed',
          ...(signedIn ? { message: provider.account } : method === 'auth/respond' ? { message: 'The sign-in did not finish.' } : {}),
        });
        return { accepted: true };
      }
      case 'conversation/start':
      case 'conversation/open': {
        const conversation = this.conversations.get(params.id) ?? new Conversation(params);
        this.conversations.set(conversation.id, conversation);
        return conversation.summary();
      }
      case 'conversation/list':
        return [...this.conversations.values()].map((c) => ({ id: c.id, ended: c.ended, model: { provider: c.provider, model: c.model, ...(c.effort ? { effort: c.effort } : {}) } }));
      case 'conversation/submit': {
        const conversation = this.conversation(params.conversation);
        if (!conversation.requests.has(params.requestId)) {
          const submission = conversation.requests.size + 1;
          conversation.requests.set(params.requestId, submission);
          if (conversation.run) {
            conversation.waiting.push({ submission, requestId: params.requestId, author: params.author, text: params.text });
            conversation.change([['s', ['state', 'inbox'], conversation.waiting.map(({ author, text }) => ({ author, text }))]]);
          } else {
            void this.play(conversation);
          }
        }
        return { submission: conversation.requests.get(params.requestId), requestId: params.requestId, status: 'placed' };
      }
      case 'conversation/interrupt':
        return this.interrupt(this.conversation(params.conversation), params);
      case 'conversation/continue':
        return this.continueRun(this.conversation(params.conversation));
      case 'conversation/background':
        return this.background(this.conversation(params.conversation), params);
      case 'job/stop':
        return this.stopJob(this.conversation(params.conversation), params);
      case 'conversation/select_model':
        this.selectModel(this.conversation(params.conversation), params.selection ?? {});
        return null;
      case 'approval/resolve':
        return this.resolve(this.conversation(params.conversation), params);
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
      for (const watch of this.stateWatchers) if (watch.peer === peer) this.stateWatchers.delete(watch);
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
        for (const watch of this.stateWatchers) if (watch.peer === peer && watch.id === requestId) this.stateWatchers.delete(watch);
      }
      return;
    }
    try {
      const result = this.handle(peer, frame.id, frame.method, frame.params ?? {});
      if (result !== undefined) peer.send({ id: frame.id, result });
    } catch (error) {
      const message = String(error?.message || error);
      const tag = error?.tag ?? message;
      peer.send({ id: frame.id, error: { _tag: 'Cause', code: 0, message, data: [{ _tag: 'Fail', error: { _tag: tag, ...(error?.tag ? { message } : {}) } }] } });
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

// A provider's terminal sign-in: asks for the code its page would show, and exits 0 when given it.
function login() {
  process.stdout.write('Paste the code the sign-in page shows: ');
  let typed = '';
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', (data) => {
    typed += data;
    if (!typed.includes('\n')) return;
    const ok = typed.trim() === MOCK_SIGMA_SIGN_IN_CODE;
    process.stdout.write(ok ? 'Signed in.\n' : 'That code did not work.\n');
    process.exit(ok ? 0 : 1);
  });
}

function readAccounts(home) {
  try {
    return JSON.parse(fs.readFileSync(path.join(home, MOCK_SIGMA_ACCOUNTS), 'utf8'));
  } catch {
    return [{ id: MOCK_SIGMA_MODEL.provider, name: 'Claude', status: 'ready' }];
  }
}

function signInEnded(state) {
  return !['starting', 'waiting', 'verifying'].includes(state.phase);
}

function installEnded(state) {
  return !['downloading', 'verifying'].includes(state.phase);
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
  else if (command === 'login') login();
  else if (command === '--version' || command === 'version') console.log('sigma mock');
  else {
    console.error(`mock sigma: unknown command ${command ?? ''}`);
    process.exit(2);
  }
}
