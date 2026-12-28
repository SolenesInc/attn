#!/usr/bin/env node

import { randomUUID } from 'node:crypto';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { MOCK_AGENT_STATES } from './goValues.generated.mjs';
import { MOCK_CLAUDE_VERSION } from './mockClaudeChat.mjs';

export { MOCK_AGENT_STATES };

export const MOCK_AGENT_CONFIG = '.attn-mock-agent.json';
export const MOCK_MODEL_CALLS = 'mock-model-calls.json';

const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const executablePath = fileURLToPath(import.meta.url);

function resolveFixturePath(cwd, value) {
  return path.isAbsolute(value) ? value : path.join(cwd, value);
}

// Mirrors POLL_RETRY_MS in internal/claudemod/mod/hooks/register.tsx.
const CLAUDE_MOD_POLL_RETRY_MS = 1000;
const REPLYING_ACTIONS = ['reply', 'attn', 'exec'];
const ACTION_TYPES = ['reply', 'delay', 'touch', 'wait_for_file', 'attn', 'capture', 'exec'];
const CAPTURE_SOURCES = ['prompt'];

// Header and prompt glyph are what scenarioAgents.mjs reads to call a pane
// ready, so an agent the mock stands in for must be recognisable by both.
const MOCK_AGENT_FLAVORS = {
  // harness_signals.go reads claude's resting title by its ✳; any other leading
  // rune is unclassified, and an unsettled heartbeat never reaches idle.
  claude: { header: 'Claude Code mock agent', prompt: '❯ ', resting: '✳ ', newConversation: '/clear' },
  codex: { header: 'OpenAI Codex mock agent', prompt: '› ', resting: '', newConversation: '/new' },
};

export const MOCK_AGENT_AGENTS = Object.keys(MOCK_AGENT_FLAVORS);
export const MOCK_AGENT_EXECUTABLE = executablePath;
export const MOCK_AGENT_MODEL = 'mock-agent-1';
export const MOCK_CODEX_VERSION = '1.0.0';
const MOCK_CODEX_STATE_DIR = 'ATTN_MOCK_CODEX_STATE_DIR';

function mockCodexState(name) {
  const dir = String(process.env[MOCK_CODEX_STATE_DIR] || '').trim();
  if (!dir) return '';
  try {
    return fs.readFileSync(path.join(dir, name), 'utf8').trim();
  } catch {
    return '';
  }
}

export function mockCodexVersion() {
  return mockCodexState('version') || MOCK_CODEX_VERSION;
}

function mockCodexLatest() {
  return mockCodexState('latest') || mockCodexVersion();
}

function mockCodexUpdate() {
  const dir = String(process.env[MOCK_CODEX_STATE_DIR] || '').trim();
  if (!dir) {
    console.error('Could not detect how Codex was installed');
    process.exitCode = 1;
    return;
  }
  const latest = mockCodexLatest();
  fs.writeFileSync(path.join(dir, 'version'), `${latest}\n`);
  console.log(`Codex updated to ${latest}`);
}

export function mockAgentName(agent) {
  const name = String(agent || '').trim().toLowerCase();
  return MOCK_AGENT_AGENTS.includes(name) ? name : 'codex';
}

// internal/transcript/discovery.go resolves both roots this way; the mock has to
// land inside the same walk or the daemon cannot map a session to a resume target.
export function agentHomeRoots(env = process.env) {
  const toolHome = String(env.ATTN_TOOL_HOME || '').trim() || os.homedir();
  const codexHome = String(env.CODEX_HOME || '').trim() || path.join(toolHome, '.codex');
  return {
    toolHome,
    codexSessions: path.join(codexHome, 'sessions'),
    claudeProjects: path.join(toolHome, '.claude', 'projects'),
  };
}

// Mirrors claudeProjectDir() in internal/harness/internal/claude/cli.go.
export function claudeTranscriptPath(cwd, id, env = process.env) {
  const project = String(cwd).replaceAll('/', '-').replaceAll('.', '-');
  return path.join(agentHomeRoots(env).claudeProjects, project, `${id}.jsonl`);
}

export function codexTranscriptPath(id, startedAt = new Date(), env = process.env) {
  const [date, clock] = startedAt.toISOString().split('T');
  const [year, month, day] = date.split('-');
  const stamp = `${date}T${clock.slice(0, 8).replaceAll(':', '-')}`;
  return path.join(agentHomeRoots(env).codexSessions, year, month, day, `rollout-${stamp}-${id}.jsonl`);
}

export function mockTranscriptPath({ agent, cwd, id, resumable, startedAt = new Date(), env = process.env }) {
  // attn reads a Claude conversation's id from its transcript's name, as `<id>.jsonl`.
  if (!resumable) return path.join(cwd, '.attn-mock-agent', mockAgentName(agent) === 'claude' ? `${id}.jsonl` : `rollout-${id}.jsonl`);
  return mockAgentName(agent) === 'claude'
    ? claudeTranscriptPath(cwd, id, env)
    : codexTranscriptPath(id, startedAt, env);
}

export function mockAgentFlavor(agent) {
  return MOCK_AGENT_FLAVORS[String(agent || '').trim().toLowerCase()] || MOCK_AGENT_FLAVORS.codex;
}

// Every row is drawn to the pane's width so the harness's width, density and
// native-paint gates see an agent TUI rather than two words on a blank screen.
export function mockAgentSplash({ header, cwd = '', cols = 80 }) {
  const width = Math.max(24, Math.trunc(Number(cols) || 80)) - 1;
  const inner = width - 4;
  const row = (text) => `│ ${String(text).slice(0, inner).padEnd(inner)} │`;
  return [
    `╭${'─'.repeat(width - 2)}╮`,
    row(header),
    row(`no model is called; replies come from ${MOCK_AGENT_CONFIG}`),
    row(`cwd ${cwd}`),
    `╰${'─'.repeat(width - 2)}╯`,
  ];
}

export function stateMarker(state) {
  return `<!-- attn:state=${state} -->`;
}

export function markerStateForActions(actions) {
  const list = Array.isArray(actions) ? actions : [];
  const named = list.filter((action) => action?.state);
  if (named.length > 0) return named[named.length - 1].state;
  return list.some((action) => REPLYING_ACTIONS.includes(action?.type)) ? 'waiting_input' : 'idle';
}

function validateCapture(action, label) {
  if (typeof action.name !== 'string' || !action.name.trim()) throw new Error(`${label} capture needs a name`);
  const from = action.from ?? 'prompt';
  if (!CAPTURE_SOURCES.includes(from)) {
    throw new Error(`${label} captures from ${JSON.stringify(from)}, want one of ${CAPTURE_SOURCES.join(', ')}`);
  }
  if (typeof action.pattern !== 'string' || !action.pattern) throw new Error(`${label} capture needs a pattern`);
  try {
    new RegExp(action.pattern);
  } catch (error) {
    throw new Error(`${label} capture pattern ${JSON.stringify(action.pattern)} does not compile: ${error.message}`);
  }
}

function validateActions(actions, label) {
  if (!Array.isArray(actions)) throw new Error(`${label} must be an array`);
  for (const action of actions) {
    if (!action || typeof action.type !== 'string') throw new Error(`${label} has an action without a type`);
    if (!ACTION_TYPES.includes(action.type)) {
      throw new Error(`${label} has unsupported action type ${JSON.stringify(action.type)}`);
    }
    if (action.type === 'capture') validateCapture(action, label);
    if (action.type === 'exec' && (typeof action.cmd !== 'string' || !action.cmd.trim())) {
      throw new Error(`${label} exec needs a cmd`);
    }
    if (action.state !== undefined && !MOCK_AGENT_STATES.includes(action.state)) {
      throw new Error(`${label} has state ${JSON.stringify(action.state)}, want one of ${MOCK_AGENT_STATES.join(', ')}`);
    }
  }
}

export function validateMockAgentConfig(config) {
  if (!config || config.version !== 1) throw new Error('mock agent config version must be 1');
  if (!Array.isArray(config.turns)) throw new Error('mock agent config turns must be an array');
  if (config.minimumWorkingMs !== undefined && (!Number.isFinite(config.minimumWorkingMs) || config.minimumWorkingMs < 0)) {
    throw new Error('mock agent minimumWorkingMs must be a non-negative number');
  }
  if (config.resumable !== undefined && typeof config.resumable !== 'boolean') {
    throw new Error('mock agent resumable must be a boolean');
  }
  if (config.ignoreSigterm !== undefined && typeof config.ignoreSigterm !== 'boolean') {
    throw new Error('mock agent ignoreSigterm must be a boolean');
  }
  if (config.refuseThreadStart !== undefined && (typeof config.refuseThreadStart?.text !== 'string' || typeof config.refuseThreadStart?.releasePath !== 'string')) {
    throw new Error('mock agent refuseThreadStart needs text and releasePath strings');
  }
  for (const [index, turn] of config.turns.entries()) {
    if (typeof turn?.includes !== 'string' || !turn.includes) {
      throw new Error(`mock agent turn ${index} needs a non-empty includes value`);
    }
    if (turn.submitHook !== undefined && typeof turn.submitHook !== 'boolean') {
      throw new Error(`mock agent turn ${index} submitHook must be a boolean`);
    }
    validateActions(turn.actions, `mock agent turn ${index}`);
  }
  validateActions(config.defaultActions ?? [], 'mock agent defaultActions');
  return config;
}

export function selectMockAgentTurn(config, input) {
  return config.turns.find((candidate) => input.includes(candidate.includes)) ?? {
    actions: config.defaultActions ?? [],
  };
}

export function parseMockAgentArgv(argv = []) {
  const args = argv.map(String);
  const separator = args.indexOf('--');
  const head = separator === -1 ? args : args.slice(0, separator);
  const initialPrompt = separator === -1 ? '' : args.slice(separator + 1).join(' ');
  const valueAfter = (index) => {
    const value = head[index + 1];
    return value === undefined || value.startsWith('-') ? '' : value;
  };
  const launch = { argv: args, sessionId: '', resumeSessionId: '', resumePicker: false };
  head.forEach((token, index) => {
    if (token === '--session-id') launch.sessionId = valueAfter(index);
    if (token !== '-r' && token !== 'resume') return;
    launch.resumeSessionId = valueAfter(index);
    launch.resumePicker = !launch.resumeSessionId;
  });
  return { ...launch, initialPrompt };
}

export function interpolateCaptures(value, captures) {
  return String(value).replace(/\{\{([A-Za-z0-9_]+)\}\}/g, (whole, name) => {
    const captured = captures instanceof Map ? captures.get(name) : captures?.[name];
    if (captured === undefined) {
      const known = [...(captures instanceof Map ? captures.keys() : Object.keys(captures ?? {}))];
      throw new Error(`${whole} has nothing captured under ${name}; captured so far: ${known.join(', ') || '(nothing)'}`);
    }
    return captured;
  });
}

export function captureFromPrompt(action, prompt) {
  const match = new RegExp(action.pattern).exec(prompt);
  if (!match) {
    throw new Error(`capture ${action.name} found no ${JSON.stringify(action.pattern)} in the prompt: ${JSON.stringify(prompt)}`);
  }
  return match[1] ?? match[0];
}

export function mockAgentTitle(name, state, resting = '') {
  const label = name || 'mock agent';
  return state === 'working' ? `\u2838 ${label} working` : `${resting}${label} ready`;
}

export function createMockAgentInputParser(onPrompt) {
  const markers = [
    { value: '\u001b[200~', paste: true },
    { value: '\u001b[201~', paste: false },
  ];
  let pending = '';
  let prompt = '';
  let inPaste = false;
  let lastWasCR = false;

  return (chunk) => {
    pending += chunk;
    while (pending) {
      const marker = markers.find((candidate) => pending.startsWith(candidate.value));
      if (marker) {
        pending = pending.slice(marker.value.length);
        inPaste = marker.paste;
        continue;
      }
      if (markers.some((candidate) => candidate.value.startsWith(pending))) return;

      const char = pending[0];
      pending = pending.slice(1);
      if (char === '\r' || char === '\n') {
        if (char === '\n' && lastWasCR) {
          lastWasCR = false;
          continue;
        }
        lastWasCR = char === '\r';
        if (inPaste) {
          prompt += '\n';
        } else {
          const submitted = prompt.trim();
          prompt = '';
          if (submitted) onPrompt(submitted);
        }
        continue;
      }
      lastWasCR = false;
      prompt += char;
    }
  };
}

export function writeMockAgentFixture(cwd, config) {
  const checked = validateMockAgentConfig({ version: 1, ...config });
  fs.mkdirSync(cwd, { recursive: true });
  const configPath = path.join(cwd, MOCK_AGENT_CONFIG);
  fs.writeFileSync(configPath, `${JSON.stringify(checked, null, 2)}\n`, 'utf8');
  return { configPath, executablePath };
}

function claudeModRequest(socketPath, method, requestPath, body) {
  return new Promise((resolve, reject) => {
    const payload = body === undefined ? '' : JSON.stringify(body);
    const request = http.request({ socketPath, method, path: requestPath, headers: { 'content-type': 'application/json', 'content-length': Buffer.byteLength(payload) } }, (response) => {
      let text = '';
      response.setEncoding('utf8');
      response.on('data', (chunk) => { text += chunk; });
      response.on('end', () => resolve({ status: response.statusCode, text }));
    });
    request.on('error', reject);
    request.end(payload);
  });
}

// Claude Code loads attn's mod from --plugin-dir, and the mod finds the daemon through these two variables.
function claudeModLink(argv, env) {
  const link = {
    terminal: String(env.ATTN_TERMINAL_ID || ''),
    socketPath: String(env.ATTN_CLAUDE_MOD_SOCKET || ''),
    reportsStops: env.ATTN_CLAUDE_MOD_REPORTS_STOPS === '1',
  };
  return argv.includes('--plugin-dir') && link.terminal && link.socketPath ? link : null;
}

// Mirrors the fake mod in internal/testworld/terminal_mod.go; the two must not drift.
function connectMockClaudeMod({ terminal, socketPath, reportsStops }, submit) {
  const instance = randomUUID();
  let turnRunning = false;
  let turn = 0;
  let holdEnded = false;
  let held = [];
  let givenBack = [];

  const post = (requestPath, body) => claudeModRequest(socketPath, 'POST', requestPath, { terminal, instance, ...body }).catch(() => ({ status: 0, text: '' }));
  const sendGivenBack = async () => {
    if (givenBack.length === 0) return;
    const answer = await post('/claude/return', { returns: givenBack });
    if (answer.status !== 200) return;
    const { settled } = JSON.parse(answer.text);
    givenBack = givenBack.filter((message) => !settled?.includes(message.id));
  };
  const endHold = (endedTurn) => {
    if (!turnRunning || endedTurn !== String(turn)) return;
    holdEnded = true;
    givenBack.push(...held.filter((message) => message.user_words === true).map((message) => ({ ...message, turn: 'steer' })));
    held = held.filter((message) => message.user_words !== true);
  };
  const place = (message) => {
    if (message.kind === 'compact') return post('/claude/compacted', { id: message.id, outcome: 'compacted' });
    if (message.kind === 'end_hold') return endHold(message.turn);
    if (turnRunning && holdEnded && message.user_words === true) return post('/claude/ack', { id: message.id, outcome: 'for_typing' });
    if (turnRunning) {
      held.push(message);
      return post('/claude/ack', { id: message.id, outcome: 'held' });
    }
    submit(message.text);
    return post('/claude/ack', { id: message.id, outcome: 'submitted' });
  };
  const pollForever = async () => {
    for (;;) {
      await sendGivenBack();
      const query = new URLSearchParams({ terminal, instance, ...(turnRunning ? { turn: String(turn) } : {}) });
      const answer = await claudeModRequest(socketPath, 'GET', `/claude/next?${query}`).catch(() => ({ status: 0, text: '' }));
      if (answer.status === 409) return;
      if (answer.status === 200) await place(JSON.parse(answer.text));
      else if (answer.status !== 204) await delay(CLAUDE_MOD_POLL_RETRY_MS);
    }
  };
  pollForever();

  return {
    reportsStops,
    reportTurnEnd(transcriptPath) { return post('/claude/stop', { transcript_path: transcriptPath }); },
    turnStarted() {
      if (turnRunning) return;
      turnRunning = true;
      turn += 1;
      post('/claude/turn', { turn: String(turn), running: true });
    },
    turnEnded() {
      if (turnRunning) post('/claude/turn', { turn: String(turn), running: false });
      turnRunning = false;
      holdEnded = false;
      const asUser = held.some((message) => message.user_words === true);
      const inVoice = (message) => (message.user_words === true) === asUser;
      const prompt = held.filter(inVoice);
      held = held.filter((message) => !inVoice(message));
      if (prompt.length === 0) return;
      submit(prompt.map((message) => message.text).join('\n\n'));
      for (const message of prompt) post('/claude/ack', { id: message.id, outcome: 'submitted', ring: message.ring });
    },
  };
}

function runAttn(args, input = '') {
  return spawnSync(process.env.ATTN_WRAPPER_PATH || 'attn', args, {
    encoding: 'utf8',
    env: process.env,
    input,
  });
}

function requireAttn(args, input = '') {
  const result = runAttn(args, input);
  if (result.error || result.status !== 0) {
    const detail = (result.stderr || result.stdout || result.error?.message || 'unknown error').trim();
    throw new Error(`attn ${args.join(' ')} failed: ${detail}`);
  }
  return result.stdout || '';
}

function transcriptRecord(type, payload) {
  return JSON.stringify({ timestamp: new Date().toISOString(), type, payload });
}

export function sessionMetaRecord({ id, cwd, launch }) {
  return transcriptRecord('session_meta', { id, timestamp: new Date().toISOString(), cwd, source: 'cli', launch });
}

export function conversationHeaderRecords({ agent, id, cwd, launch, model = MOCK_AGENT_MODEL }) {
  const records = [sessionMetaRecord({ id, cwd, launch })];
  if (mockAgentName(agent) === 'codex') records.push(transcriptRecord('turn_context', { model }));
  return records;
}

// rust/attn-transcript/src/transcript/usage.rs reads a codex turn's tokens off event_msg/token_count
// and claude's off the assistant message; a repeated usage value is dropped as a re-read.
export function messageRecords({ agent, role, text, sequence, model = MOCK_AGENT_MODEL }) {
  const usage = { input: 900 + sequence * 10, cached: 100, output: 20 + sequence };
  if (mockAgentName(agent) === 'claude') {
    const message = { role, content: [{ type: 'text', text }] };
    if (role === 'assistant') {
      message.id = `msg_mock_${sequence}`;
      message.model = model;
      message.usage = {
        input_tokens: usage.input,
        output_tokens: usage.output,
        cache_read_input_tokens: usage.cached,
        cache_creation_input_tokens: 0,
      };
    }
    return [JSON.stringify({ type: role, uuid: `mock-${sequence}-${role}`, timestamp: new Date().toISOString(), message })];
  }
  const records = [transcriptRecord('response_item', {
    type: 'message',
    role,
    content: [{ type: role === 'assistant' ? 'output_text' : 'input_text', text }],
  })];
  if (role === 'assistant') {
    records.push(transcriptRecord('event_msg', {
      type: 'token_count',
      info: {
        last_token_usage: { input_tokens: usage.input, cached_input_tokens: usage.cached, output_tokens: usage.output },
      },
    }));
  }
  return records;
}

export function transcriptMessages(text) {
  const messages = [];
  for (const line of String(text).split('\n')) {
    if (!line.trim()) continue;
    let entry;
    try {
      entry = JSON.parse(line);
    } catch {
      continue;
    }
    const claude = entry?.message;
    const payload = entry?.type === 'response_item' ? entry.payload : null;
    const message = claude?.role ? claude : (payload?.type === 'message' ? payload : null);
    if (!message || !Array.isArray(message.content)) continue;
    const spoken = message.content.map((block) => block?.text || '').join('');
    if (spoken) messages.push({ role: message.role, text: spoken });
  }
  return messages;
}

export function transcriptTurns(text) {
  return transcriptMessages(text).filter((message) => message.role !== 'developer' && !message.text.startsWith('<!-- attn:state='));
}

function firstFileEndingWith(root, suffix) {
  const stack = [root];
  while (stack.length > 0) {
    const dir = stack.pop();
    let entries = [];
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      continue;
    }
    for (const entry of entries) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) stack.push(full);
      else if (entry.name.endsWith(suffix)) return full;
    }
  }
  return '';
}

export function findMockTranscript({ agent, cwd, id, env = process.env }) {
  const named = mockTranscriptPath({ agent, cwd, id, resumable: false });
  if (fs.existsSync(named)) return named;
  const roots = agentHomeRoots(env);
  return firstFileEndingWith(roots.claudeProjects, `${id}.jsonl`)
    || firstFileEndingWith(roots.codexSessions, `${id}.jsonl`);
}

// Every scenario launches the mock, most without a fixture: an absent one is a
// silent agent, not a crashed session.
export function readMockAgentConfig(cwd) {
  try {
    return validateMockAgentConfig(JSON.parse(fs.readFileSync(path.join(cwd, MOCK_AGENT_CONFIG), 'utf8')));
  } catch (error) {
    if (error?.code !== 'ENOENT') throw error;
    return validateMockAgentConfig({ version: 1, turns: [] });
  }
}

function runProcess(command, args, { cwd, env, input = '' }) {
  return new Promise((resolve) => {
    const child = spawn(command, args, { cwd, env });
    let stdout = '';
    let stderr = '';
    child.stdout.on('data', (chunk) => { stdout += chunk; });
    child.stderr.on('data', (chunk) => { stderr += chunk; });
    child.on('error', (error) => resolve({ status: null, stdout, stderr, error }));
    child.on('close', (status) => resolve({ status, stdout, stderr }));
    child.stdin.on('error', () => {});
    child.stdin.end(input);
  });
}

export function createMockActionRunner({ cwd, env, reply, captures = new Map() }) {
  const fill = (value) => interpolateCaptures(value, captures);

  const runExec = async (action) => {
    const args = (action.args || []).map((arg) => fill(arg));
    const command = fill(action.cmd);
    const result = await runProcess(command, args, {
      cwd: action.cwd ? resolveFixturePath(cwd, fill(action.cwd)) : cwd,
      env,
    });
    const printed = [result.stdout, result.stderr].map((part) => (part || '').trim()).filter(Boolean).join('\n');
    const label = [command, ...args].join(' ');
    if (result.error || result.status !== 0) {
      const detail = printed || result.error?.message || 'no output';
      const failure = `${label} exited ${result.status ?? 'without status'}: ${detail}`;
      if (!action.allowFailure) throw new Error(failure);
      await reply(`✗ ${failure}`, action);
      return;
    }
    await reply(printed ? `$ ${label}\n${printed}` : `$ ${label}`, action);
  };

  const runAttnAction = async (action) => {
    const args = (action.args || []).map((arg) => fill(arg));
    const result = await runProcess(env.ATTN_WRAPPER_PATH || 'attn', args, { env, input: fill(action.input || '') });
    if (result.error || result.status !== 0) {
      const detail = (result.stderr || result.stdout || result.error?.message || 'unknown error').trim();
      throw new Error(`attn ${args.join(' ')} failed: ${detail}`);
    }
    await reply(result.stdout.trim() || String(action.emptyReply || 'done'), action);
  };

  return async (action, prompt) => {
    if (action.type === 'capture') captures.set(action.name, captureFromPrompt(action, prompt));
    else if (action.type === 'exec') await runExec(action);
    else if (action.type === 'reply') await reply(String(action.text ?? ''), action);
    else if (action.type === 'delay') await delay(Number(action.ms) || 0);
    else if (action.type === 'touch') {
      const target = resolveFixturePath(cwd, String(action.path || ''));
      fs.mkdirSync(path.dirname(target), { recursive: true });
      fs.writeFileSync(target, `${action.content ?? 'ready'}\n`, 'utf8');
    } else if (action.type === 'wait_for_file') {
      const target = resolveFixturePath(cwd, String(action.path || ''));
      const deadline = Date.now() + (Number(action.timeoutMs) || 120_000);
      while (!fs.existsSync(target)) {
        if (Date.now() >= deadline) throw new Error(`timed out waiting for ${target}`);
        await delay(Number(action.pollMs) || 25);
      }
    } else if (action.type === 'attn') await runAttnAction(action);
  };
}

async function runMockAgent() {
  const cwd = process.cwd();
  const config = readMockAgentConfig(cwd);
  if (config.ignoreSigterm) process.on('SIGTERM', () => {});
  const launch = parseMockAgentArgv(process.argv.slice(2));
  const agent = mockAgentName(config.agent || process.env.ATTN_AGENT);
  const flavor = mockAgentFlavor(agent);
  const resumable = Boolean(config.resumable);
  const header = config.banner || flavor.header;
  const blocks = [];
  let phase = 'ready';
  let sequence = 0;
  let conversation = null;

  const notice = (text) => blocks.push(`• mock agent: ${text}`);
  const openConversation = (id, transcriptPath, { headerWritten = false, recordLaunch = false } = {}) => {
    conversation = { id, path: transcriptPath, written: headerWritten };
    // claude writes its transcript on the first turn, which is what leaves a
    // zero-turn session with nothing to resume; codex writes its rollout at launch.
    if (!headerWritten && (agent === 'codex' || !resumable)) writeRecords([]);
    if (recordLaunch) fs.appendFileSync(transcriptPath, `${sessionMetaRecord({ id, cwd, launch })}\n`, 'utf8');
    requireAttn(['_hook-session-start'], JSON.stringify({
      session_id: id,
      transcript_path: transcriptPath,
      cwd,
    }));
    const launchReceipt = process.env.ATTN_MOCK_AGENT_LAUNCH_RECEIPT;
    if (launchReceipt) {
      const target = resolveFixturePath(cwd, launchReceipt);
      fs.mkdirSync(path.dirname(target), { recursive: true });
      fs.writeFileSync(target, `${id}\n`, 'utf8');
    }
  };
  const writeRecords = (records) => {
    fs.mkdirSync(path.dirname(conversation.path), { recursive: true });
    if (!conversation.written) {
      const head = conversationHeaderRecords({ agent, id: conversation.id, cwd, launch });
      fs.appendFileSync(conversation.path, `${head.join('\n')}\n`, 'utf8');
      conversation.written = true;
    }
    if (records.length > 0) fs.appendFileSync(conversation.path, `${records.join('\n')}\n`, 'utf8');
  };
  const appendMessage = (role, text) => {
    sequence += 1;
    writeRecords(messageRecords({ agent, role, text, sequence }));
  };
  const startConversation = (dictatedId = launch.sessionId) => {
    const id = agent === 'claude' && dictatedId ? dictatedId : `mock-${randomUUID()}`;
    openConversation(id, mockTranscriptPath({ agent, cwd, id, resumable }));
  };
  const resumeConversation = (id = launch.resumeSessionId, { atLaunch = true } = {}) => {
    if (atLaunch && launch.resumePicker) {
      notice('no resume picker here; starting a fresh conversation');
      return false;
    }
    const found = findMockTranscript({ agent, cwd, id });
    if (!found) {
      notice(`no transcript for ${id}; ${atLaunch ? 'starting a fresh conversation' : `staying on ${conversation.id}`}`);
      return false;
    }
    const earlier = fs.readFileSync(found, 'utf8');
    // The resumed process keeps counting where the transcript stopped: attn keys a
    // claude cost observation on the message id and drops a repeated usage value.
    sequence = transcriptMessages(earlier).length;
    for (const turn of transcriptTurns(earlier)) {
      blocks.push(turn.role === 'assistant' ? `• ${turn.text.replaceAll('\n', '\n  ')}` : `${flavor.prompt}${turn.text}`);
    }
    openConversation(id, found, { headerWritten: true, recordLaunch: atLaunch });
    return true;
  };

  const setTitle = () => process.stdout.write(`\u001b]0;${mockAgentTitle(config.name, phase, flavor.resting)}\u0007`);
  const prompt = () => {
    setTitle();
    process.stdout.write(`\n${flavor.prompt}`);
  };
  const splash = () => mockAgentSplash({ header, cwd, cols: process.stdout.columns }).join('\n');
  // A resized pane has to come back at the new width, and the header exactly
  // once: the codex header-frame gate counts it over the whole screen.
  const repaint = () => {
    process.stdout.write(`\u001b[2J\u001b[H${[splash(), ...blocks].join('\n\n')}\n`);
    prompt();
  };
  const emit = (block) => {
    blocks.push(block);
    process.stdout.write(`\n${block}\n`);
  };
  const reply = (text) => {
    appendMessage('assistant', text);
    emit(`• ${text.replaceAll('\n', '\n  ')}`);
  };

  const runAction = createMockActionRunner({ cwd, env: process.env, reply });

  const stop = async (state) => {
    appendMessage('assistant', stateMarker(state));
    if (mod?.reportsStops) {
      await mod.reportTurnEnd(conversation.path);
      return;
    }
    requireAttn(['_hook-stop'], JSON.stringify({
      session_id: conversation.id,
      transcript_path: conversation.path,
      cwd,
    }));
  };

  const answer = async (raw) => {
    const input = raw.trim();
    if (!input) {
      prompt();
      return;
    }
    if (input === flavor.newConversation) {
      blocks.length = 0;
      startConversation('');
      notice(`started a new conversation ${conversation.id}`);
      repaint();
      return;
    }
    if (agent === 'claude' && input.startsWith('/resume ')) {
      blocks.length = 0;
      resumeConversation(input.slice('/resume '.length).trim(), { atLaunch: false });
      repaint();
      return;
    }
    const turn = selectMockAgentTurn(config, input);
    appendMessage('user', input);
    phase = 'working';
    mod?.turnStarted();
    setTitle();
    if (turn.submitHook !== false) {
      requireAttn(['_hook-state', 'working', 'user_prompt_submit'], JSON.stringify({ prompt: input }));
    }
    const workingSince = Date.now();
    // A turn silent for StaleAfter (60s) settles under the daemon.
    const beating = setInterval(setTitle, 500);
    try {
      const actions = turn.actions;
      for (const action of actions) await runAction(action, input);
      await delay(Math.max(0, (config.minimumWorkingMs ?? 1_500) - (Date.now() - workingSince)));
      await stop(markerStateForActions(actions));
    } finally {
      clearInterval(beating);
    }
    endTurn();
  };

  if (!launch.resumeSessionId && !launch.resumePicker) startConversation();
  else if (!resumeConversation()) startConversation('');

  repaint();
  process.stdout.on('resize', repaint);
  let turns = Promise.resolve();
  const take = (input) => {
    turns = turns.then(() => answer(input)).catch(async (error) => {
      emit(`• mock agent error: ${error.message}`);
      await stop('idle').catch(() => { /* the daemon may be closing */ });
      endTurn();
    });
  };
  const link = agent === 'claude' ? claudeModLink(launch.argv, process.env) : null;
  const mod = link && connectMockClaudeMod(link, (text) => {
    blocks.push(`${flavor.prompt}${text}`);
    process.stdout.write(`${text}\n`);
    take(text);
  });
  const endTurn = () => {
    phase = 'ready';
    prompt();
    mod?.turnEnded();
  };
  const parseInput = createMockAgentInputParser(take);
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', parseInput);
  process.stdin.resume();
  if (launch.initialPrompt.trim()) take(launch.initialPrompt);
}

// `codex app-server` as rust/attn-adapters/src/codex/models.rs drives it: answer initialize and
// model/list over JSON-RPC lines, then leave when the daemon closes stdin.
export const MOCK_AGENT_MODEL_LIST = [{ id: MOCK_AGENT_MODEL, model: MOCK_AGENT_MODEL, displayName: 'Mock agent 1', description: 'The harness stand-in model.', isDefault: true, defaultReasoningEffort: 'medium', supportedReasoningEfforts: [{ reasoningEffort: 'low' }, { reasoningEffort: 'medium' }, { reasoningEffort: 'high' }] }];
export function answerAppServerLine(line) {
  const request = JSON.parse(line);
  if (request.id === undefined) return null;
  if (request.method === 'initialize') return { id: request.id, result: { userAgent: 'mock-agent' } };
  if (request.method === 'model/list') return { id: request.id, result: { data: MOCK_AGENT_MODEL_LIST, nextCursor: null } };
  return { id: request.id, error: { message: `mock agent app-server does not know ${request.method}` } };
}
export function answerStreamJsonLine(line) {
  const request = JSON.parse(line);
  if (request.type === 'user') throw new Error('the mock agent answers no prompt over stream-json');
  if (request.type !== 'control_request') return null;
  if (request.request?.subtype === 'get_settings') {
    return { type: 'control_response', response: { subtype: 'success', request_id: request.request_id,
      response: { applied: { model: MOCK_AGENT_MODEL, effort: 'medium' } } } };
  }
  if (request.request?.subtype !== 'initialize') {
    return { type: 'control_response', response: { subtype: 'error', request_id: request.request_id,
      error: `Unsupported control request subtype: ${request.request?.subtype}`, error_code: 'unsupported_request' } };
  }
  return { type: 'control_response', response: { subtype: 'success', request_id: request.request_id,
    response: { claude_code_version: MOCK_CLAUDE_VERSION, models: [{ value: MOCK_AGENT_MODEL, displayName: 'Mock agent 1', supportsEffort: true,
      supportedEffortLevels: ['low', 'medium', 'high'] }] } } };
}
function mockCodexDoctorReport() {
  return { schemaVersion: 1, codexVersion: mockCodexVersion(), overallStatus: 'ok',
    checks: { 'updates.status': { id: 'updates.status', status: 'ok', details: { 'latest version': mockCodexLatest() } } } };
}
function isStreamJsonDiscovery(args) {
  return args.includes('--input-format') && args.includes('stream-json');
}
function isHeadlessPrint(args) {
  return args.includes('--print') && !args.includes('--input-format');
}
async function untilExists(file) {
  if (fs.existsSync(file)) return;
  await new Promise((resolve) => {
    const watcher = fs.watch(path.dirname(file), () => {
      if (!fs.existsSync(file)) return;
      watcher.close();
      resolve();
    });
    if (fs.existsSync(file)) {
      watcher.close();
      resolve();
    }
  });
}
// `claude --print` as internal/harness/internal/claude/cli.go runs a headless task: the prompt on
// stdin, one JSON result on stdout, the structured output beside the text under --json-schema.
async function answerModelCall(args) {
  const flag = (name) => args[args.indexOf(name) + 1];
  const system = args.includes('--system-prompt-file') ? fs.readFileSync(flag('--system-prompt-file'), 'utf8') : '';
  const prompt = `${system}\n${fs.readFileSync(0, 'utf8')}`;
  const fixture = (process.env.PATH || '').split(path.delimiter).map((dir) => path.join(dir, MOCK_MODEL_CALLS)).find((file) => fs.existsSync(file));
  const calls = fixture ? JSON.parse(fs.readFileSync(fixture, 'utf8')).calls : [];
  const call = calls.find((c) => prompt.includes(c.includes));
  const result = { type: 'result', num_turns: 1, total_cost_usd: 0, session_id: randomUUID() };
  if (!call) {
    process.stdout.write(`${JSON.stringify({ ...result, subtype: 'error_during_execution', is_error: true, result: `no call in ${fixture || MOCK_MODEL_CALLS} matches this prompt` })}\n`);
    process.exitCode = 1;
    return;
  }
  if (call.release) await untilExists(call.release);
  const structured = args.includes('--json-schema') ? { structured_output: JSON.parse(call.answer) } : {};
  process.stdout.write(`${JSON.stringify({ ...result, subtype: 'success', is_error: false, result: call.answer, ...structured })}\n`);
}
function runLineServer(answerLine) {
  let buffer = '';
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', (chunk) => {
    buffer += chunk;
    let newline;
    while ((newline = buffer.indexOf('\n')) !== -1) {
      const line = buffer.slice(0, newline).trim();
      buffer = buffer.slice(newline + 1);
      if (!line) continue;
      const reply = answerLine(line);
      if (reply) process.stdout.write(`${JSON.stringify(reply)}\n`);
    }
  });
  process.stdin.on('end', () => process.exit(0));
  process.stdin.resume();
}

if (process.argv[1] && path.resolve(process.argv[1]) === executablePath) {
  if (process.argv[2] === 'app-server' && process.argv.includes('--listen')) import('./mockCodexShared.mjs').then((module) => module.runSharedMockServer());
  else if (process.argv.includes('--remote')) import('./mockCodexShared.mjs').then((module) => module.runSharedMockView()).catch((error) => { console.error(error); process.exitCode = 1; });
  else if (process.argv[2] === 'app-server') runLineServer(answerAppServerLine);
  else if (process.argv[2] === '--version') console.log(`codex-cli ${mockCodexVersion()}`);
  else if (process.argv[2] === 'update' && process.argv.length === 3) mockCodexUpdate();
  else if (process.argv[2] === 'doctor' && process.argv.includes('--json')) console.log(JSON.stringify(mockCodexDoctorReport()));
  else if (isStreamJsonDiscovery(process.argv.slice(2))) runLineServer(answerStreamJsonLine);
  else if (isHeadlessPrint(process.argv.slice(2))) answerModelCall(process.argv.slice(2)).catch((error) => {
    console.error(`mock model call failed: ${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 1;
  });
  else runMockAgent().catch((error) => {
    console.error(`mock agent failed: ${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 1;
  });
}
