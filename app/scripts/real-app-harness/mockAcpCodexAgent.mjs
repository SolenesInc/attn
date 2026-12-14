#!/usr/bin/env node

// A harness command for scenarios: mockAcpAgent.mjs standing in for codex-acp, with Codex's models,
// MOCK_ACP_CODEX_MODELS, and no word on who is signed in, as codex-acp 2.13.0 sends none.

import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { serve } from './mockAcpAgent.mjs';

export const MOCK_ACP_CODEX_EXECUTABLE = fileURLToPath(import.meta.url);
export const MOCK_ACP_CODEX_MODELS = [
  { value: 'gpt-6.2-sol', name: 'GPT-6.2 Sol' },
  { value: 'gpt-6.2-astra', name: 'GPT-6.2 Astra' },
];

if (process.argv[1] && fs.realpathSync(process.argv[1]) === MOCK_ACP_CODEX_EXECUTABLE) {
  serve({ models: MOCK_ACP_CODEX_MODELS, account: null });
}
