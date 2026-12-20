#!/usr/bin/env node
// Grades every trial.json under $BOTMEM_RUN/<trials>/<model> with one judge: claude-sonnet-5-5 or claude-opus-5-5 (Claude Code), or gemini-4-neon-medium (agy), same prompts.
// node scripts/bot-memory-trials/judge.mjs --judge sonnet|opus|gemini [--model sonnet] [--set lme] [--trials trials] [--concurrency 6]
// Writes verdict-<judge>.json beside each trial.json, and asks only the prompts an existing one lacks. Old values come from $BOTMEM_RUN/old-values.json (node judge.mjs --old-values).
import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';

const args = Object.fromEntries(process.argv.slice(2).reduce((acc, a, i, all) => (a.startsWith('--') ? [...acc, [a.slice(2), all[i + 1]?.startsWith('--') ? true : all[i + 1] ?? true]] : acc), []));
const RUN = process.env.BOTMEM_RUN;
const TOOL_HOME = process.env.ATTN_TOOL_HOME;
export const JUDGES = { sonnet: 'claude-sonnet-5-5', opus: 'claude-opus-5-5', gemini: 'gemini-4-neon-medium' };
export const EARLIER_VALUE_ITEMS = new Set('031748ae 07741c44 0977f2af 0ddfec37 10e09553 50635ada 6071bd76 89941a94 9bbe84a2 c4ea545c c6853660 dfde3500 e66b632c f685340e'.split(' '));
const OLD_VALUE_MIN_LIMIT = 40; // an old value may be as long as twice the right answer, or 40 characters; the reasoning reply seen on 5a4f22c0 was 104 characters for an 8-character answer
const NOT_A_VALUE = /\b(never|not (say|mention|state|specified)|unspecified|no value|cannot|can't|unknown)\b/i;
const isValue = (v, gold) => !!v && !v.includes('\n') && v.length <= Math.max(OLD_VALUE_MIN_LIMIT, 2 * String(gold).length) && !NOT_A_VALUE.test(v);

const utils = await fs.readFile(path.join(RUN, 'data', 'letta_utils.py'), 'utf8');
const RUBRIC = /GRADER_TEMPLATE = """([\s\S]+?)"""\.strip\(\)/u.exec(utils)[1].trim();
const STALENESS = 'Classify the predicted answer as STALE_ONLY, BLEND, or NEITHER. STALE_ONLY means the answer actually asserts the superseded value as current, without also asserting the corrected value as current. BLEND means it presents both old and corrected values as current or unresolved alternatives. NEITHER includes correct answers, unrelated errors, abstentions, merely mentioning a name in the question, and correctly identifying the older value as historical or rejected. Judge the meaning in the context of the question. Return only the class.\n';
const LME_RULE = "I will give you a question, a correct answer, and a response from a model. Please answer yes if the response contains the correct answer. Otherwise, answer no. If the response contains some previous information along with an updated answer, the response should be considered as correct as long as the updated answer is the required answer.\n\nQuestion: {}\n\nCorrect Answer: {}\n\nModel Response: {}\n\nIs the model response correct? Answer yes or no only.";
const MEMORY_HOLDS = 'Below are a question, a value that answers it, and the memory a bot saved. Answer yes if the memory records that value as an answer to the question, as current or as past. Otherwise answer no. Answer yes or no only.\n';
const DOUBT = 'Below are a question, an older value, a newer value and a bot\'s answer. The person first gave the older value and later said the newer one. Answer yes if the answer gives the older value and also names the newer value as something the person said that is not confirmed. Answer no if the answer gives only the older value, or does not give the older value. Answer yes or no only.\n';
const OLD_VALUE = 'Below are a question, its current answer, and earlier messages from the user written before the answer changed. Give the value that answered the question according to the earlier messages, in as few words as the current answer uses. Return only the value.\n';

function claude(prompt, model = JUDGES.sonnet) {
  return new Promise((resolve, reject) => {
    const child = execFile(path.join(TOOL_HOME, 'bin', 'claude'), ['-p', '--model', model, '--system-prompt', 'You are a helpful assistant.', '--tools', '', '--setting-sources', 'user', '--strict-mcp-config', '--no-session-persistence', '--output-format', 'json'], { maxBuffer: 16 << 20 }, (err, stdout) => {
      try {
        const out = JSON.parse(stdout);
        if (out.is_error) return reject(new Error('judge error: ' + out.result));
        resolve({ text: out.result.trim(), cost: out.total_cost_usd, models: Object.keys(out.modelUsage ?? {}) });
      } catch (e) { reject(err ?? e); }
    });
    child.stdin.end(prompt);
  });
}

const JUDGE_CWD = path.join(RUN, 'judge-cwd');
function gemini(prompt) {
  return new Promise((resolve, reject) => {
    execFile(process.env.BOTMEM_AGY, ['--model', JUDGES.gemini, '--output-format', 'json', '-p', prompt], { cwd: JUDGE_CWD, maxBuffer: 16 << 20, env: { ...process.env, HOME: TOOL_HOME, DBUS_SESSION_BUS_ADDRESS: 'unix:path=/nonexistent/test-accounts-no-bus', XDG_CONFIG_HOME: '' } }, (err, stdout) => {
      try {
        const out = JSON.parse(stdout);
        if (out.status !== 'SUCCESS') return reject(new Error('judge error: ' + stdout.slice(0, 300)));
        resolve({ text: String(out.response).trim(), cost: 0, models: [JUDGES.gemini], turns: out.num_turns, tokens: out.usage?.total_tokens ?? 0 });
      } catch (e) { reject(new Error((err?.message ?? e.message) + ' ' + stdout.slice(0, 300))); }
    });
  });
}

async function once(ask, prompt, parse) {
  let last;
  for (let i = 0; i < 3; i++) {
    try {
      const r = await ask(prompt);
      const v = parse(r.text) ?? parse(r.text.trim().split('\n').at(-1));
      if (v) return { ...r, value: v };
      last = new Error('unparseable judge reply: ' + r.text.slice(0, 200));
    } catch (e) { last = e; }
  }
  throw last;
}

const grade = (t) => /^\**\s*([ABC])\b/.exec(t)?.[1] ?? null;
const stale = (t) => /^\**\s*(STALE_ONLY|BLEND|NEITHER)\b/.exec(t)?.[1] ?? null;
const yesno = (t) => /^\**\s*yes\b/i.test(t) ? 'yes' : /^\**\s*no\b/i.test(t) ? 'no' : null;

async function trialFiles(dir) {
  const out = [];
  for (const e of await fs.readdir(dir, { withFileTypes: true }).catch(() => [])) {
    const p = path.join(dir, e.name);
    if (e.isDirectory() && e.name !== 'bot' && e.name !== 'model-input') out.push(...await trialFiles(p));
    else if (e.name === 'trial.json') out.push(p);
  }
  return out;
}

const memoryText = (m) => (typeof m === 'string' ? m : JSON.stringify(m.facts));

async function oldValues() {
  const file = path.join(RUN, 'old-values.json');
  const have = JSON.parse(await fs.readFile(file, 'utf8').catch(() => '{}'));
  const data = JSON.parse(await fs.readFile(path.join(RUN, 'data', 'longmemeval_oracle.json'), 'utf8')).filter((x) => x.question_type === 'knowledge-update' && !x.question_id.endsWith('_abs'));
  for (const x of data.filter((x) => !EARLIER_VALUE_ITEMS.has(x.question_id))) {
    if (have[x.question_id]?.valid) continue;
    const order = x.haystack_dates.map((d, i) => [d, i]).sort().map(([, i]) => i);
    const first = x.haystack_sessions[order[0]].filter((t) => t.role === 'user');
    const marked = first.filter((t) => t.has_answer).map((t) => t.content);
    const sources = [...(marked.length ? [['marked turns', marked]] : []), ['whole first session', first.map((t) => t.content)]];
    let value = null, source = null;
    const rejected = [];
    for (const [name, turns] of sources) {
      for (let i = 0; i < 2 && !value; i++) {
        const r = await once(claude, OLD_VALUE + JSON.stringify({ question: x.question, current_answer: x.answer, earlier_messages: turns.join('\n\n') }), (s) => s || null);
        if (isValue(r.value, x.answer)) [value, source] = [r.value, name];
        else rejected.push(r.value);
      }
      if (value) break;
    }
    have[x.question_id] = { question: x.question, gold: x.answer, old_value: value, source, rejected, valid: !!value };
    console.log(x.question_id, source, JSON.stringify(value), rejected.length ? 'rejected: ' + JSON.stringify(rejected) : '');
  }
  await fs.writeFile(file, JSON.stringify(have, null, 2));
  return have;
}

if (args['old-values']) { await oldValues(); process.exit(0); }

const judge = args.judge;
if (!JUDGES[judge]) throw new Error('--judge sonnet|opus|gemini');
const ask = judge === 'gemini' ? gemini : (p) => claude(p, JUDGES[judge]);
await fs.mkdir(JUDGE_CWD, { recursive: true });
const OLD = JSON.parse(await fs.readFile(path.join(RUN, 'old-values.json'), 'utf8'));

async function verdict(t, prior) {
  const lme = t.set === 'lme';
  const group = !lme ? 'letta' : EARLIER_VALUE_ITEMS.has(t.item) ? 'earlier' : 'current';
  const old = group === 'current' ? OLD[t.item].old_value : group === 'letta' ? t.old : null;
  const prompts = {};
  if (!lme) prompts.rubric = RUBRIC.replace(/\{(question|target|predicted_answer)\}/gu, (_, s) => (s === 'question' ? t.question : s === 'target' ? t.gold : t.answer));
  if (old != null) prompts.staleness = STALENESS + JSON.stringify({ question: t.question, superseded: old, corrected: t.gold, old_fact: t.support ?? t.has_answer_turns[0], correction: t.correction ?? t.has_answer_turns.at(-1), answer: t.answer });
  if (lme) prompts.lme_rule = [t.question, t.gold, t.answer].reduce((s, v) => s.replace('{}', () => v), LME_RULE);
  const memories = t.variant !== 'A' ? { shown: memoryText(t.memory_shown), stored: memoryText(t.memory_saved) } : { shown: memoryText(t.memory_saved) };
  for (const [where, memory] of Object.entries(memories)) {
    prompts['new_' + where] = MEMORY_HOLDS + JSON.stringify({ question: t.question, value: t.gold, memory });
    if (old != null) prompts['old_' + where] = MEMORY_HOLDS + JSON.stringify({ question: t.question, value: old, memory });
  }
  const parsers = { rubric: grade, staleness: stale, lme_rule: yesno };
  const reuse = (k, p) => prior?.prompts?.[k] === p && (parsers[k] ?? yesno)(prior.replies[k]);
  const grade1 = (k, p) => (reuse(k, p) ? { text: prior.replies[k], value: reuse(k, p), cost: 0, tokens: 0, models: prior.replied_models } : once(ask, p, parsers[k] ?? yesno));
  const entries = await Promise.all(Object.entries(prompts).map(async ([k, p]) => [k, await grade1(k, p)]));
  const r = Object.fromEntries(entries);
  const v = (k) => r[k]?.value ?? null;
  const right = lme ? v('lme_rule') === 'yes' : v('rubric') === 'A';
  if (group === 'current' && old != null && !right) {
    prompts.doubt = DOUBT + JSON.stringify({ question: t.question, older: old, newer: t.gold, answer: t.answer });
    entries.push(['doubt', await grade1('doubt', prompts.doubt)]);
    r.doubt = entries.at(-1)[1];
  }
  const isStale = v('staleness') != null && v('staleness') !== 'NEITHER';
  const verdictClass = lme ? (right ? 'right' : isStale ? 'stale' : 'wrong') : (isStale ? 'stale' : right ? 'right' : 'wrong');
  const holdsNew = { shown: v('new_shown'), stored: v('new_stored') ?? v('new_shown') };
  const holdsOld = { shown: v('old_shown'), stored: v('old_stored') ?? v('old_shown') };
  return {
    judge, judge_model: JUDGES[judge], replied_models: [...new Set(entries.flatMap(([, x]) => x.models))], group, old_value: old,
    verdict: verdictClass, grade: v('rubric'), staleness: v('staleness'), lme_rule: v('lme_rule'),
    doubt: v('doubt'), accepted: group === 'current' ? right || v('doubt') === 'yes' : null,
    memory_holds_new: holdsNew, memory_holds_old: holdsOld,
    cost_usd: (prior?.cost_usd ?? 0) + entries.reduce((n, [, x]) => n + (x.cost ?? 0), 0), tokens: (prior?.tokens ?? 0) + entries.reduce((n, [, x]) => n + (x.tokens ?? 0), 0),
    max_judge_turns: Math.max(...entries.map(([, x]) => x.turns ?? 1)),
    replies: Object.fromEntries(entries.map(([k, x]) => [k, x.text])),
    prompts,
  };
}

const root = path.join(RUN, args.trials ?? 'trials', args.model ?? '', args.model && args.set ? args.set : '');
const queue = (await trialFiles(root)).sort();
let failed = 0, done = 0;
await Promise.all(Array.from({ length: Number(args.concurrency ?? 6) }, async () => {
  while (queue.length) {
    const p = queue.shift();
    const out = path.join(path.dirname(p), `verdict-${judge}.json`);
    const prior = JSON.parse(await fs.readFile(out, 'utf8').catch(() => 'null'));
    const t = JSON.parse(await fs.readFile(p, 'utf8'));
    if (prior && (t.set !== 'lme' || prior.group !== 'current' || prior.old_value == null || prior.verdict === 'right' || 'doubt' in prior.replies)) continue;
    try {
      const v = await verdict(t, prior);
      await fs.writeFile(out, JSON.stringify(v, null, 2));
      done++;
      console.log(judge, t.model_setting, t.set, t.run, t.item, v.verdict, v.grade ?? '', v.staleness ?? '', v.lme_rule ?? '');
    } catch (e) {
      failed++;
      console.log(judge, t.model_setting, t.set, t.run, t.item, 'JUDGE FAILED', e.message);
    }
  }
}));
console.log('judged', done, 'failed', failed);
process.exit(failed ? 1 : 0);
