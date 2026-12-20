#!/usr/bin/env node

// An ACP agent on stdio for scenarios, as internal/fakeagent/acp_scripted.go is for Go tests; mockAcpCodexAgent.mjs
// runs it as codex-acp. Its sessions offer the models it is given and MOCK_ACP_EFFORTS as config options and start on
// the first of each. After each session/new it says who is signed in, when it is given an account. It answers each
// prompt by the words of its last block, the user's, after the catch-up attn puts in front when the chat switched to it:
//
//   hold <name>     says "holding <name>", then holds the turn until attn cancels it
//   model           answers "on <model> at <effort>", the config options it runs the turn on
//   anything else   answers "you said: <words>"

import readline from 'node:readline';

export const MOCK_ACP_EFFORTS = ['default', 'low', 'medium', 'high'];

export function serve({ models, account = null }) {
  const config = { model: models[0].value, effort: MOCK_ACP_EFFORTS[0] };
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
      options: models,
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
        reply(id, {
          protocolVersion: 1, agentCapabilities: { loadSession: true, sessionCapabilities: { resume: {}, systemPrompt: {} } }, authMethods: [],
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
