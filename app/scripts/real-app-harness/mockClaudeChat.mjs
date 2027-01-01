#!/usr/bin/env node

// A harness command for scenarios: claude as a Claude chat runs it, over stream-json on stdio, as
// internal/fakeagent/claude_chat.go does for Go tests. initialize answers MOCK_CLAUDE_MODELS, the version
// attn pins, the signed-in account internal/fakeagent/journals/claude.accounts.json recorded and, when it was sent MCP servers, that it applied them; get_settings names the model the alias "default" runs and no effort, as
// Claude Code 2.1.353 does with no effort set. It answers each turn by the user's words, the last paragraph of
// the message, after the catch-up attn puts in front when the chat switched to it:
//
//   hold <name>     says "holding <name>", then holds the turn until attn interrupts it
//   model           answers "on <model> at <effort>", the model and effort it runs the turn on
//   noted <s> <words>  answers "noted", and from then on each ring of attn's inbox with <words>, <s> seconds after it came
//   week <percent> <hours>  from now on answers get_usage, in every chat of this folder, as an account that used
//                   <percent> of its weekly limit, which resets in <hours>; attn asks at most every five minutes
//   limit           ends the turn as an account that reached its weekly limit, which resets in 48 hours
//   anything else   answers "you said: <words>", then "[<n> images: <media type> <bytes> bytes, …]" when the
//                   message came with images
//
// Once a turn has run, set_model is answered after the replayed line that says so, as Claude Code 2.1.358 does
// (permissions/allow-bash-then-set-model in internal/sdkparity/corpus/recordings).
//
// Words sent while a turn holds wait for it, as the CLI's wait for a running tool, and attn's interrupt drops them
// (interrupt/cancel-queued-message in internal/sdkparity/corpus/scenarios).

import crypto from 'node:crypto';
import fs from 'node:fs';
import readline from 'node:readline';
import { fileURLToPath } from 'node:url';

const USED = { five: '.mock-claude-five.json', week: '.mock-claude-week.json' };

export const MOCK_CLAUDE_CHAT_EXECUTABLE = fileURLToPath(import.meta.url);
export const MOCK_CLAUDE_VERSION = '2.1.353';
export const MOCK_CLAUDE_MODELS = [
  { value: 'default', displayName: 'Default (recommended)', description: 'Opus 5.5', resolvedModel: 'claude-opus-5-5', supportsEffort: true, supportedEffortLevels: ['low', 'medium', 'high'] },
  { value: 'haiku', displayName: 'Haiku 5.5', description: 'Haiku 5.5 · a scripted model', resolvedModel: 'claude-haiku-5-5', supportsEffort: true, supportedEffortLevels: ['low', 'medium', 'high'] },
  { value: 'opus', displayName: 'Opus 5.5', description: 'Opus 5.5 · a scripted model', resolvedModel: 'claude-opus-5-5', supportsEffort: true, supportedEffortLevels: ['low', 'medium', 'high'] },
];
const INBOX_RING = '📬';
const RECORDED_ACCOUNTS = new URL('../../../internal/fakeagent/journals/claude.accounts.json', import.meta.url);

function signedInAccount() {
  return JSON.parse(fs.readFileSync(RECORDED_ACCOUNTS, 'utf8')).accounts['claude.ai'];
}

function versionOf(model) {
  return MOCK_CLAUDE_MODELS.find(({ value }) => value === (model || 'default'))?.resolvedModel ?? model;
}

function flag(args, name) {
  for (let i = 0; i < args.length; i += 1) {
    if (args[i] === name) return args[i + 1] ?? '';
    if (args[i].startsWith(`${name}=`)) return args[i].slice(name.length + 1);
  }
  return '';
}

function contentText(content) {
  if (typeof content === 'string') return content;
  return (content ?? []).flatMap((block) => (typeof block === 'string' ? block : block?.text ?? [])).join('\n');
}

function contentImages(content) {
  if (typeof content === 'string') return '';
  const images = (content ?? []).filter((block) => block?.type === 'image').map(({ source }) => `${source.media_type} ${Buffer.from(source.data, 'base64').length} bytes`);
  return images.length === 0 ? '' : ` [${images.length} images: ${images.join(', ')}]`;
}

export function serve(args = process.argv.slice(2)) {
  if (args.length === 1 && args[0] === '--version') {
    process.stdout.write(`${MOCK_CLAUDE_VERSION} (Claude Code)\n`);
    process.exit(0);
  }
  const session = flag(args, '--resume') || crypto.randomUUID();
  const config = { model: versionOf(flag(args, '--model')), effort: flag(args, '--effort') || 'default' };
  let open = null;
  let queued = [];
  let turns = 0;
  let noted = null;
  let answering = null;
  const send = (frame) => process.stdout.write(`${JSON.stringify(frame.type === 'control_response' ? frame : { ...frame, uuid: crypto.randomUUID() })}\n`);
  const idle = () => send({ type: 'system', subtype: 'session_state_changed', state: 'idle', sdk_host_only: true });
  const result = (failed, text) => ({
    type: 'result', subtype: failed ? 'error_during_execution' : 'success', is_error: failed, result: text, num_turns: 1,
    total_cost_usd: 0, session_id: session, ...(failed ? {} : { usage: { input_tokens: 10, output_tokens: 5 } }),
  });
  const say = (turn, text) => send({
    type: 'assistant', session_id: session, parent_tool_use_id: null,
    message: { id: `msg_mock_${turn}`, role: 'assistant', type: 'message', model: config.model, content: [{ type: 'text', text }] },
  });
  const turn = ({ prompt, images }) => {
    turns += 1;
    const n = turns;
    send({ type: 'system', subtype: 'session_state_changed', state: 'running', sdk_host_only: true });
    send({ type: 'system', subtype: 'init', session_id: session, model: config.model, tools: [], mcp_servers: [] });
    const words = prompt.split('\n\n').at(-1).trim();
    const [command, arg] = words.split(' ', 2);
    if (command === 'hold') {
      open = n;
      say(n, `holding ${arg}`);
      return;
    }
    if (noted !== null && prompt.includes(INBOX_RING)) {
      open = n;
      answering = setTimeout(() => {
        open = null;
        finish(n, noted.words);
      }, noted.seconds * 1000);
      return;
    }
    if (command === 'noted') {
      const [, seconds, said] = words.match(/^noted (\d+) (.+)$/s);
      noted = { seconds: Number(seconds), words: said };
      finish(n, 'noted');
      return;
    }
    if (command === 'week' || command === 'five') {
      const [, percent, hours] = words.split(' ').map(Number);
      const resetsAt = new Date(Date.now() + hours * 3_600_000).toISOString();
      fs.writeFileSync(USED[command], JSON.stringify({ utilization: percent, resets_at: resetsAt }));
      finish(n, `${command} told`);
      return;
    }
    if (command === 'limit') {
      const resetsAt = Math.floor(Date.now() / 1000) + 48 * 3600;
      send({ type: 'rate_limit_event', session_id: session, rate_limit_info: { status: 'rejected', resetsAt, rateLimitType: 'seven_day', utilization: 1, isUsingOverage: false } });
      send(result(true, "You've hit your weekly limit"));
      idle();
      return;
    }
    finish(n, command === 'model' ? `on ${config.model} at ${config.effort}` : `you said: ${words}${images}`);
  };
  const finish = (n, text) => {
    say(n, text);
    send(result(false, text));
    idle();
    if (queued.length > 0) {
      const next = queued;
      queued = [];
      turn({ prompt: next.map(({ prompt }) => prompt).join('\n'), images: next.map(({ images }) => images).join('') });
    }
  };
  const answer = (requestId, response = {}) => send({ type: 'control_response', response: { subtype: 'success', request_id: requestId, response } });

  const lines = readline.createInterface({ input: process.stdin });
  lines.on('line', (line) => {
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      return;
    }
    if (message.type === 'user') {
      const said = { prompt: contentText(message.message?.content), images: contentImages(message.message?.content) };
      if (open !== null) queued.push(said);
      else turn(said);
      return;
    }
    if (message.type !== 'control_request') return;
    const request = message.request ?? {};
    switch (request.subtype) {
      case 'initialize':
        answer(message.request_id, {
          models: MOCK_CLAUDE_MODELS, claude_code_version: MOCK_CLAUDE_VERSION,
          account: signedInAccount(),
          ...(Object.keys(request.mcpServers ?? {}).length > 0 ? { mcp_servers_applied: true } : {}),
        });
        break;
      case 'get_settings':
        answer(message.request_id, { applied: { model: MOCK_CLAUDE_MODELS[0].resolvedModel } });
        break;
      case 'get_usage': {
        const [five_hour, seven_day] = [USED.five, USED.week].map((file) => (fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, 'utf8')) : null));
        const known = five_hour !== null || seven_day !== null;
        answer(message.request_id, { rate_limits_available: known, rate_limits: known ? { five_hour, seven_day } : null });
        break;
      }
      case 'set_model':
        config.model = versionOf(request.model);
        if (turns > 0) {
          send({
            type: 'user', session_id: session, parent_tool_use_id: null, isReplay: true,
            message: { role: 'user', content: `<local-command-stdout>Set model to \`${request.model}\`</local-command-stdout>` },
            local_command_run: { command: 'model', args: request.model },
          });
        }
        answer(message.request_id);
        break;
      case 'apply_flag_settings':
        config.effort = request.settings?.effortLevel || config.effort;
        answer(message.request_id);
        break;
      case 'interrupt':
        answer(message.request_id, { still_queued: [] });
        queued = [];
        clearTimeout(answering);
        if (open !== null) {
          open = null;
          send({ ...result(true, ''), terminal_reason: 'aborted_tools' });
          idle();
        }
        break;
      default:
        answer(message.request_id);
    }
  });
  lines.on('close', () => process.exit(0));
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === MOCK_CLAUDE_CHAT_EXECUTABLE) {
  serve();
}
