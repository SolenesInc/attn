#!/usr/bin/env node

// A harness command for scenarios: an ACP agent on stdio that stands in for claude-agent-acp, as
// internal/fakeagent/acp_scripted.go does for Go tests. Its sessions offer MOCK_ACP_MODELS and
// MOCK_ACP_EFFORTS as config options and start on the first of each, the stand-ins claude-agent-acp
// 0.115.1 lists: a model "Default (recommended)" whose description names the model it runs, and an
// effort "Default" that names none. After each session/new it says
// who is signed in, MOCK_ACP_ACCOUNT, as claude-agent-acp 0.115.1 does. To a client that declares JetBrains'
// AIR in initialize, it states MOCK_ACP_EFFORTS without the stand-in as each model's efforts, as claude-agent-acp
// 0.115.1 states each model's. It answers each prompt by the
// words of its last block, the user's, after the catch-up attn puts in front when the chat switched to it:
//
//   hold <name>     says "holding <name>", then holds the turn until attn cancels it
//   model           answers "on <model> at <effort>", the config options it runs the turn on
//   anything else   answers "you said: <words>"

import fs from 'node:fs';
import readline from 'node:readline';
import { fileURLToPath } from 'node:url';

export const MOCK_ACP_AGENT_EXECUTABLE = fileURLToPath(import.meta.url);
export const MOCK_ACP_MODELS = [
  { value: 'default', name: 'Default (recommended)', description: 'Opus' },
  { value: 'haiku', name: 'Haiku 5.5', description: 'Haiku 5.5 · a scripted model' },
  { value: 'opus', name: 'Opus 5.5', description: 'Opus 5.5 · a scripted model' },
];
export const MOCK_ACP_EFFORTS = ['default', 'low', 'medium', 'high'];
export const MOCK_ACP_ACCOUNT = 'Claude subscription';

export function serve({ models = MOCK_ACP_MODELS, account = MOCK_ACP_ACCOUNT } = {}) {
  const config = { model: models[0].value, effort: MOCK_ACP_EFFORTS[0] };
  const air = { version: 1, capabilities: [] };
  let airClient = false;
  let cancel = null;
  const send = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
  const reply = (id, result) => send({ id, result });
  const refuse = (id, code, message) => send({ id, error: { code, message } });
  const say = (sessionId, text) => send({
    method: 'session/update',
    params: { sessionId, update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text } } },
  });
  const configOptions = () => [
    {
      id: 'model', name: 'Model', category: 'model', type: 'select', currentValue: config.model,
      options: airClient
        ? models.map((m) => ({ ...m, _meta: { jetbrains: { air: { version: 1, reasoningEfforts: { values: MOCK_ACP_EFFORTS.slice(1) } } } } }))
        : models,
    },
    {
      id: 'effort', name: 'Effort', category: 'thought_level', type: 'select', currentValue: config.effort,
      options: MOCK_ACP_EFFORTS.map((value) => ({ value, name: value[0].toUpperCase() + value.slice(1) })),
    },
  ];
  const cancelled = () => new Promise((resolve) => {
    cancel = () => {
      cancel = null;
      resolve();
    };
  });
  const prompt = async (id, sessionId, words) => {
    const [command, arg] = words.split(' ', 2);
    if (command === 'hold') {
      say(sessionId, `holding ${arg}`);
      await cancelled();
      reply(id, { stopReason: 'cancelled' });
      return;
    } else if (command === 'model') {
      say(sessionId, `on ${config.model} at ${config.effort}`);
    } else {
      say(sessionId, `you said: ${words}`);
    }
    reply(id, { stopReason: 'end_turn', usage: { inputTokens: 10, outputTokens: 5, totalTokens: 15 } });
  };

  const lines = readline.createInterface({ input: process.stdin });
  lines.on('line', (line) => {
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      return;
    }
    const { id, method, params = {} } = message;
    switch (method) {
      case 'initialize':
        airClient = Boolean(params.clientCapabilities?._meta?.jetbrains?.air);
        reply(id, {
          protocolVersion: 1, agentCapabilities: { loadSession: true, sessionCapabilities: { resume: {}, systemPrompt: {} } }, authMethods: [],
          ...(airClient ? { _meta: { jetbrains: { air } } } : {}),
        });
        break;
      case 'session/new':
        reply(id, { sessionId: `mock-${process.pid}`, configOptions: configOptions() });
        if (account) send({ method: 'auth/status_update', params: { state: 'authenticated', accounts: [{ label: account, active: true }] } });
        break;
      case 'session/resume':
      case 'session/load':
        reply(id, { configOptions: configOptions() });
        break;
      case 'session/set_config_option': {
        const values = params.configId === 'model' ? models.map((m) => m.value) : params.configId === 'effort' ? MOCK_ACP_EFFORTS : [];
        if (!values.includes(params.value)) {
          refuse(id, -32602, `no value ${params.value} for ${params.configId}`);
          break;
        }
        config[params.configId] = params.value;
        reply(id, { configOptions: configOptions() });
        break;
      }
      case 'session/cancel':
        cancel?.();
        break;
      case 'session/prompt':
        prompt(id, params.sessionId, (params.prompt ?? []).at(-1)?.text ?? '');
        break;
      default:
        if (id !== undefined && method) refuse(id, -32601, `no ${method}`);
    }
  });
  lines.on('close', () => process.exit(0));
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === MOCK_ACP_AGENT_EXECUTABLE) {
  serve();
}
