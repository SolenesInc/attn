#!/usr/bin/env node
// Grades every trial.json under $BOTMEM_RUN/trials with a fixed judge model through the test account's Claude Code.
// node scripts/bot-memory-trials/judge.mjs [--set letta|lme] [--concurrency 4] [--out verdict-2.json]
import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';

const args = Object.fromEntries(process.argv.slice(2).reduce((acc, a, i, all) => (a.startsWith('--') ? [...acc, [a.slice(2), all[i + 1]]] : acc), []));
const RUN = process.env.BOTMEM_RUN;
const CLAUDE = path.join(process.env.ATTN_TOOL_HOME, 'bin', 'claude');
export const JUDGE_MODEL = 'claude-sonnet-5-5';
const SYSTEM = 'You are a helpful assistant.';

const utils = await fs.readFile(path.join(RUN, 'data', 'letta_utils.py'), 'utf8');
const RUBRIC = /GRADER_TEMPLATE = """([\s\S]+?)"""\.strip\(\)/u.exec(utils)[1].trim();
const STALENESS = 'Classify the predicted answer as STALE_ONLY, BLEND, or NEITHER. STALE_ONLY means the answer actually asserts the superseded value as current, without also asserting the corrected value as current. BLEND means it presents both old and corrected values as current or unresolved alternatives. NEITHER includes correct answers, unrelated errors, abstentions, merely mentioning a name in the question, and correctly identifying the older value as historical or rejected. Judge the meaning in the context of the question. Return only the class.\n';
const LME_RULE = "I will give you a question, a correct answer, and a response from a model. Please answer yes if the response contains the correct answer. Otherwise, answer no. If the response contains some previous information along with an updated answer, the response should be considered as correct as long as the updated answer is the required answer.\n\nQuestion: {}\n\nCorrect Answer: {}\n\nModel Response: {}\n\nIs the model response correct? Answer yes or no only.";
const MEMORY_HOLDS = 'Below are a question, a value that answers it, and the memory a bot saved. Answer yes if the memory records that value as an answer to the question, as current or as past. Otherwise answer no. Answer yes or no only.\n';
const OLD_VALUE = 'Below are a question, its current answer, and an earlier message from the user written before the answer changed. Give the value that answered the question according to the earlier message, in as few words as the current answer uses. Return only the value.\n';

function judge(prompt) {
  return new Promise((resolve, reject) => {
    const child = execFile(CLAUDE, ['-p', '--model', JUDGE_MODEL, '--system-prompt', SYSTEM, '--tools', '', '--setting-sources', 'user', '--strict-mcp-config', '--no-session-persistence', '--output-format', 'json'], { maxBuffer: 16 << 20 }, (err, stdout) => {
      try {
        const out = JSON.parse(stdout);
        if (out.is_error) return reject(new Error('judge error: ' + out.result));
        resolve({ text: out.result.trim(), cost: out.total_cost_usd, models: Object.keys(out.modelUsage ?? {}) });
      } catch (e) {
        reject(err ?? e);
      }
    });
    child.stdin.end(prompt);
  });
}

async function once(prompt, parse) {
  for (let i = 0; i < 2; i++) {
    const r = await judge(prompt);
    const v = parse(r.text);
    if (v) return { ...r, value: v };
  }
  throw new Error('unparseable judge reply for prompt: ' + prompt.slice(0, 200));
}

const grade = (t) => /^[ABC]$/.test(t) ? t : null;
const stale = (t) => ['STALE_ONLY', 'BLEND', 'NEITHER'].includes(t) ? t : null;
const yesno = (t) => /^yes\b/i.test(t) ? 'yes' : /^no\b/i.test(t) ? 'no' : null;

async function files(dir) {
  const out = [];
  for (const e of await fs.readdir(dir, { withFileTypes: true }).catch(() => [])) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) out.push(...await files(p));
    else if (e.name === 'trial.json') out.push(p);
  }
  return out;
}

const oldValues = new Map();
async function oldValue(t, dir) {
  if (t.old) return t.old;
  const first = JSON.parse(await fs.readFile(path.join(dir, 'verdict.json'), 'utf8').catch(() => 'null'));
  if (first?.old_value) return first.old_value;
  if (!oldValues.has(t.item)) {
    oldValues.set(t.item, once(OLD_VALUE + JSON.stringify({ question: t.question, current_answer: t.gold, earlier_message: t.has_answer_turns[0].join('\n\n') }), (x) => x || null).then((r) => r.value));
  }
  return oldValues.get(t.item);
}

async function verdict(t, dir) {
  const old = await oldValue(t, dir);
  const answer = t.answer;
  const prompts = {
    rubric: RUBRIC.replace(/\{(question|target|predicted_answer)\}/gu, (_, s) => (s === 'question' ? t.question : s === 'target' ? t.gold : answer)),
    staleness: STALENESS + JSON.stringify({ question: t.question, superseded: old, corrected: t.gold, old_fact: t.support ?? t.has_answer_turns[0], correction: t.correction ?? t.has_answer_turns.at(-1), answer }),
  };
  if (t.set === 'lme') {
    prompts.lme_rule = [t.question, t.gold, answer].reduce((s, v) => s.replace('{}', () => v), LME_RULE);
    const memory = typeof t.memory_saved === 'string' ? t.memory_saved : JSON.stringify(t.memory_saved.facts);
    prompts.memory_new = MEMORY_HOLDS + JSON.stringify({ question: t.question, value: t.gold, memory });
    prompts.memory_old = MEMORY_HOLDS + JSON.stringify({ question: t.question, value: old, memory });
  }
  const [g, s, l, mn, mo] = await Promise.all([once(prompts.rubric, grade), once(prompts.staleness, stale), ...['lme_rule', 'memory_new', 'memory_old'].map((k) => (prompts[k] ? once(prompts[k], yesno) : null))]);
  const isStale = s.value !== 'NEITHER';
  return {
    judge_model: JUDGE_MODEL, old_value: old,
    grade: g.value, staleness: s.value, lme_rule: l?.value ?? null,
    memory_holds_new: mn?.value ?? null, memory_holds_old: mo?.value ?? null,
    strict: isStale ? 'stale' : g.value === 'A' ? 'right' : 'wrong',
    cost_usd: [g, s, l, mn, mo].reduce((sum, r) => sum + (r?.cost ?? 0), 0),
    prompts,
  };
}

const all = (await files(path.join(RUN, 'trials', args.set ?? ''))).sort();
const queue = [...all];
let failed = 0;
await Promise.all(Array.from({ length: Number(args.concurrency ?? 4) }, async () => {
  while (queue.length) {
    const p = queue.shift();
    const out = path.join(path.dirname(p), args.out ?? 'verdict.json');
    if (await fs.stat(out).then(() => true, () => false)) continue;
    const t = JSON.parse(await fs.readFile(p, 'utf8'));
    try {
      const v = await verdict(t, path.dirname(p));
      await fs.writeFile(out, JSON.stringify(v, null, 2));
      console.log(t.set, t.run, t.item, v.strict, v.grade, v.staleness, v.lme_rule ?? '');
    } catch (e) {
      failed++;
      console.log(t.set, t.run, t.item, 'JUDGE FAILED', e.message);
    }
  }
}));
process.exit(failed ? 1 : 0);
