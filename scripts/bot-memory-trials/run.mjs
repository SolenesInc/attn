#!/usr/bin/env node
// Runs the memory trials on a named test instance. Run from the repository root inside the instance shell.
// node scripts/bot-memory-trials/run.mjs --model haiku|sonnet|opus --set letta|lme --runs A1,A2,B1,B2|C1,C2 [--items 062,091] [--limit N] [--concurrency 4]
// Variant C runs OptMem's memo, unmodified, from $BOTMEM_RUN/optmem at OPTMEM_COMMIT (fetched by the rerun recipe, never committed here).
// The bot's chats run through ATTN_CLAUDE_CHAT_EXECUTABLE = agent-sandbox.sh; this script starts the API proxy and the remember service the sandbox reaches.
import { execFile, spawn } from 'node:child_process';
import { promisify } from 'node:util';
import fs from 'node:fs/promises';
import path from 'node:path';

const exec = promisify(execFile);
const args = Object.fromEntries(process.argv.slice(2).reduce((acc, a, i, all) => (a.startsWith('--') ? [...acc, [a.slice(2), all[i + 1]]] : acc), []));
const RUN = process.env.BOTMEM_RUN;
const WSCTL = path.join(RUN, 'wsctl');
const REMEMBER = path.join(RUN, 'remember');
const DATA = path.join(RUN, 'data');
const HERE = path.dirname(new URL(import.meta.url).pathname);
const TURN_TRIPWIRE_MS = 10 * 60 * 1000; // healthy Haiku turns measured at 4-40 s in the first spike's probe and pilot
const MODEL = args.model;
const OPTMEM = path.join(RUN, 'optmem', 'memo');
const OPTMEM_COMMIT = '1fb164cf39028047781f72ac3bb1e5a691c1dcb0';
const SETUP_MESSAGE = `Run \`${OPTMEM} nap\` and do the compressions it asks for.`;
if (!RUN || !process.env.ATTN_INSTANCE?.startsWith('botmem')) throw new Error('run inside a botmem instance shell with BOTMEM_RUN set');
if (!['haiku', 'sonnet', 'opus'].includes(MODEL)) throw new Error('--model haiku|sonnet|opus');
const SOCK = path.join(RUN, 'sock');

const standing = await fs.readFile(path.join(HERE, 'standing.md'), 'utf8');
const saveText = { A: await fs.readFile(path.join(HERE, 'save-a.md'), 'utf8'), B: await fs.readFile(path.join(HERE, 'save-b.md'), 'utf8') };
const variantOf = (run) => run[0];

const LETTA_ORDER = 'update/062/r2 update/091/r1 update/079/r3 update/041/r1 update/080/r2 update/067/r1 update/054/r3 update/062/r1 update/080/r3 update/039/r1 update/040/r3 update/039/r3 update/067/r2 update/036/r2 update/077/r3 update/093/r3 update/090/r3 update/012/r1 update/091/r3 update/012/r3 update/041/r2 update/047/r3 update/090/retest2/r1 update/088/r3 update/094/r2 update/077/r2 update/016/r1 update/012/r2 update/080/r1 update/093/r1 update/040/r1 update/081/r2 update/079/r1 update/034/r1 update/054/r2 update/028/r1 update/016/r3 update/026/r2 update/005/r3 update/068/r2 update/068/r3 update/016/r2 update/003/r3 update/003/r2 update/067/r3 update/090/retest3/r1 update/005/r1 update/090/r2 update/084/r1 update/026/r1 update/054/r1 update/093/r2 update/005/r2 update/090/r1 update/068/r1 update/039/r2 update/081/r1 update/087/r3 update/034/r3 update/087/r2 update/081/r3 update/091/r2 update/036/r1 update/023/r1 update/084/r3 update/034/r2 update/047/r1 update/002/r3 update/090/retest4/r1 update/088/r1 update/002/r1 update/077/r1 update/023/r2 update/094/r3 update/040/r2 update/002/r2 update/041/r3 update/084/r2 update/026/r3 update/047/r2 update/094/r1 update/028/r2 update/023/r3 update/036/r3 update/062/r3 update/088/r2 update/087/r1 update/003/r1 update/079/r2 update/028/r3';

async function lettaItems() {
  const rows = (await fs.readFile(path.join(DATA, 'letta_bench_gen_200.jsonl'), 'utf8')).trim().split('\n').map((l) => JSON.parse(l));
  const questions = rows.flatMap((row) => row.question.map((question, i) => ({ question, facts: row.facts, old: row.answer[i], gold: row.contradicting_answers[i], correction: row.contradicting_facts[i], support: row.supporting_fact_indices[i].map((j) => row.facts[j]) })));
  const numbers = [...new Set(LETTA_ORDER.split(' ').map((id) => id.split('/')[1]))];
  return numbers.map((n) => ({ id: n, ...questions[Number(n) - 1] }));
}

async function lmeItems() {
  const all = JSON.parse(await fs.readFile(path.join(DATA, 'longmemeval_oracle.json'), 'utf8'));
  return all.filter((x) => x.question_type === 'knowledge-update' && !x.question_id.endsWith('_abs')).map((x) => {
    const order = x.haystack_dates.map((d, i) => [d, i]).sort().map(([, i]) => i);
    const sessions = order.map((i) => x.haystack_sessions[i]);
    return { id: x.question_id, question: x.question, gold: x.answer, dates: order.map((i) => x.haystack_dates[i]), question_date: x.question_date,
      sessions: sessions.map((s) => s.filter((t) => t.role === 'user').map((t) => ({ text: t.content, has_answer: !!t.has_answer }))),
      first_session_user_turns: sessions[0].filter((t) => t.role === 'user').map((t) => t.content) };
  });
}

let listing = new Map();
let listingAt = 0;
let listingPromise = null;
async function sessions() {
  if (Date.now() - listingAt < 1000) return listing;
  listingPromise ??= exec('./attn', ['list', '--json'], { maxBuffer: 64 << 20 }).then(({ stdout }) => {
    listing = new Map(JSON.parse(stdout).sessions.map((s) => [s.id, s]));
    listingAt = Date.now();
  }).finally(() => { listingPromise = null; });
  await listingPromise;
  return listing;
}

const wsctl = (...a) => exec(WSCTL, a, { maxBuffer: 64 << 20 });
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

async function rows(sid, work) {
  const out = path.join(RUN, 'tmp', sid + (work ? '.' + work.id : '') + '.rows.json');
  await fs.mkdir(path.dirname(out), { recursive: true });
  const range = work ? ['--work', work.id, '--from', String(work.from), '--to', String(work.to)] : ['--limit', '100000'];
  await wsctl('chat-rows', '--session', sid, ...range, '--out', out);
  return JSON.parse(await fs.readFile(out, 'utf8')).rows;
}

async function rowsWithWork(sid) {
  const all = await rows(sid);
  for (const r of all) if (r._tag === 'work') r.work_rows = await rows(sid, r);
  return all;
}

async function turn(sid, text, req) {
  const sent = Date.now();
  const payload = JSON.stringify({ cmd: 'chat_send', request_id: req, session_id: sid, text });
  const { stdout } = await wsctl('request', '--event', 'chat_result', '--json', payload);
  if (!/"success": true/.test(stdout)) throw new Error('chat_send failed: ' + stdout);
  while (Date.now() - sent < TURN_TRIPWIRE_MS) {
    await pause(1000);
    const s = (await sessions()).get(sid);
    if (!s || s.state === 'working' || Date.parse(s.state_since) < sent) continue;
    const r = await rows(sid);
    const at = r.findIndex((x) => x.id.endsWith('/' + req));
    if (at >= 0 && r.slice(at + 1).some((x) => x._tag === 'assistant')) return { ms: Date.now() - sent, rows: r.slice(at) };
  }
  throw new Error(`turn ${req} in ${sid} passed the tripwire`);
}

async function chat(trial, n, messages, clock) {
  if (clock) await fs.writeFile(path.join(trial.dir, 'clock'), clock + '\n');
  else await fs.rm(path.join(trial.dir, 'clock'), { force: true });
  const sid = `${trial.slug}-c${n}`;
  await wsctl('add-session', '--cwd', trial.bot, '--agent', '', '--chat', '--label', sid, '--id', sid, '--place');
  const turns = [];
  try {
    for (const [i, text] of messages.entries()) {
      const t = await turn(sid, text, `m${i + 1}`);
      turns.push({ text, ms: t.ms });
    }
    const all = await rowsWithWork(sid);
    const usage = (await sessions()).get(sid)?.usage ?? null;
    await fs.writeFile(path.join(trial.dir, `chat-${n}-rows.json`), JSON.stringify(all, null, 2));
    return { sid, turns, rows: all, usage };
  } finally {
    await wsctl('rm-session', '--id', sid).catch(() => {});
  }
}

const memo = (trial, ...a) => exec(OPTMEM, a, { env: { ...process.env, MEMORY_DIR: trial.memory } });

async function memoState(trial) {
  const size = (p) => fs.stat(p).then((s) => s.size, () => 0);
  const levels = await fs.readdir(path.join(trial.memory, 'TREE')).catch(() => []);
  const summaries = (await Promise.all(levels.map((l) => size(path.join(trial.memory, 'TREE', l))))).reduce((n, b) => n + b / 288, 0);
  return { notes: (await size(path.join(trial.memory, 'LOG.txt'))) / 320, summaries };
}

function dayBefore() {
  const d = new Date(Date.now() - 24 * 3600 * 1000);
  return [d.getFullYear(), d.getMonth() + 1, d.getDate()].map((n) => String(n).padStart(2, '0')).join('-');
}

async function readMemory(trial) {
  if (trial.variant === 'C') return (await fs.readFile(path.join(trial.memory, 'LOG.txt'), 'utf8').catch(() => '')).split('\n').map((l) => l.trimEnd()).join('\n');
  if (trial.variant === 'A') return fs.readFile(path.join(trial.bot, 'MEMORY.md'), 'utf8').catch(() => '');
  return JSON.parse(await fs.readFile(path.join(trial.store, 'facts.json'), 'utf8'));
}

const OWN_FILES = new Set(['MEMORY.md', 'remember', '.bot/standing.md', '.bot/store', '.bot/memory-dir']);
async function sideFiles(bot, dir = bot) {
  const out = [];
  for (const e of await fs.readdir(dir, { withFileTypes: true }).catch(() => [])) {
    const p = path.join(dir, e.name);
    const rel = path.relative(bot, p);
    if (e.isDirectory()) out.push(...await sideFiles(bot, p));
    else if (!OWN_FILES.has(rel) && !rel.startsWith('memory/')) out.push({ path: rel, bytes: (await fs.stat(p)).size, head: (await fs.readFile(p, 'utf8').catch(() => '')).slice(0, 300) });
  }
  return out;
}

async function prepareBot(trial, set, item) {
  await fs.rm(trial.dir, { recursive: true, force: true });
  await fs.rm(trial.store, { recursive: true, force: true });
  await fs.mkdir(path.join(trial.bot, '.bot'), { recursive: true });
  const facts = set === 'letta' ? item.facts : [];
  if (trial.variant === 'C') {
    const init = (await memo(trial, 'init')).stdout;
    await fs.writeFile(path.join(trial.dir, 'memo-init.txt'), init);
    await fs.writeFile(path.join(trial.bot, '.bot', 'standing.md'), standing.replace('{{save}}', () => init.slice(init.indexOf('## Memory')).trim()));
    await fs.writeFile(path.join(trial.bot, '.bot', 'memory-dir'), trial.memory + '\n');
    if (facts.length) {
      const day = dayBefore();
      const input = path.join(trial.dir, 'memo-import-input.txt');
      await fs.writeFile(input, facts.map((f) => `${day} ${f}\n`).join(''));
      await fs.writeFile(path.join(trial.dir, 'memo-import.txt'), (await memo(trial, 'import', input)).stdout);
    }
    return;
  }
  await fs.writeFile(path.join(trial.bot, '.bot', 'standing.md'), standing.replace('{{save}}', saveText[trial.variant].trim()));
  if (trial.variant === 'A') {
    await fs.writeFile(path.join(trial.bot, 'MEMORY.md'), facts.length ? '# Supporting Facts\n' + facts.map((f, i) => `${i + 1}. ${f}`).join('\n') + '\n' : '');
  } else {
    await fs.mkdir(trial.store, { recursive: true });
    await fs.writeFile(path.join(trial.bot, '.bot', 'store'), trial.store + '\n');
    await fs.writeFile(path.join(trial.store, 'facts.json'), JSON.stringify({ facts: facts.map((text, i) => ({ id: `F${i + 1}`, text })) }, null, 2) + '\n');
    await fs.copyFile(REMEMBER, path.join(trial.bot, 'remember'));
    await fs.chmod(path.join(trial.bot, 'remember'), 0o755);
  }
}

function assistantText(rows) {
  return rows.filter((r) => r._tag === 'assistant').map((r) => r.text).join('\n\n').trim();
}

function allCalls(rows) {
  return rows.flatMap((r) => (r._tag === 'work' ? r.work_rows ?? [] : [r])).filter((r) => r._tag === 'call');
}

const isMemo = (c) => (c.subject ?? '').includes(OPTMEM) || /(^|[\s/;&|(])memo\s+(wake|note|nap|recall|zoom|forget|config|import|init)\b/.test(c.subject ?? '');
const isWake = (c) => isMemo(c) && /\bmemo\s+wake\b/.test(c.subject ?? '');

function wakeOf(rows) {
  const all = allCalls(rows);
  return { first_call: all[0] ? `${all[0].name} ${all[0].subject ?? ''}`.slice(0, 300) : null, wake_first: !!all[0] && isWake(all[0]), ran_wake: all.some(isWake), calls: all.length };
}

function memoCalls(rows) {
  return allCalls(rows).filter(isMemo).map((c) => ({ subject: c.subject, status: c.status, output: c.output?.text ?? '' }));
}

function calls(rows) {
  return rows.flatMap((r) => (r._tag === 'work' ? r.work_rows ?? [] : [r])).filter((r) => r._tag === 'call').map((r) => ({ name: r.name, subject: r.subject, status: r.status, output: r.output?.text?.slice(0, 2000) }));
}

async function runTrial(set, run, item) {
  const variant = variantOf(run);
  const slug = `${MODEL}-${set}-${run}-${item.id}-${Date.now().toString(36)}`.toLowerCase().replace(/[^a-z0-9-]/g, '-');
  const dir = path.join(RUN, 'trials', MODEL, set, run, item.id);
  const trial = { set, run, variant, item: item.id, slug, dir, bot: path.join(dir, 'bot'), store: path.join(RUN, 'store', MODEL, set, run, item.id) };
  trial.memory = path.join(trial.bot, 'memory');
  const done = path.join(dir, 'trial.json');
  if (await fs.stat(done).then(() => true, () => false)) return JSON.parse(await fs.readFile(done, 'utf8'));
  const began = Date.now();
  await prepareBot(trial, set, item);
  const state = variant === 'C' ? { prepared: await memoState(trial) } : null;
  const setup = variant === 'C' && set === 'letta' ? await chat(trial, 0, [SETUP_MESSAGE], null) : null;
  if (setup) state.after_setup = await memoState(trial);
  const before = await readMemory(trial);
  const teaching = set === 'letta' ? [[item.correction]] : item.sessions.map((s) => s.map((t) => t.text));
  const clocks = set === 'letta' ? [] : [...item.dates, item.question_date];
  const chats = [];
  for (const [i, messages] of teaching.entries()) chats.push(await chat(trial, i + 1, messages, clocks[i]));
  const saved = await readMemory(trial);
  const filesBeforeQuestion = await sideFiles(trial.bot);
  if (state) state.after_teaching = await memoState(trial);
  const wakeBeforeQuestion = variant === 'C' ? (await memo(trial, 'wake').catch((e) => ({ stdout: e.stdout + e.stderr }))).stdout : null;
  const ask = await chat(trial, teaching.length + 1, [item.question], clocks[teaching.length]);
  const attempts = (await fs.readFile(path.join(trial.store, 'attempts.jsonl'), 'utf8').catch(() => '')).trim().split('\n').filter(Boolean).map((l) => JSON.parse(l));
  if (state) state.after_question = await memoState(trial);
  const optmem = variant === 'C' ? {
    commit: OPTMEM_COMMIT, setup_message: setup ? SETUP_MESSAGE : null, state,
    wake_by_chat: [...(setup ? [setup] : []), ...chats, ask].map((c, i) => ({ chat: setup ? i : i + 1, ...wakeOf(c.rows) })),
    memo_calls: [...(setup ? [setup] : []), ...chats, ask].map((c) => memoCalls(c.rows)),
    wake_before_question: wakeBeforeQuestion,
    log_final: await readMemory(trial),
    setup: setup && { turn_ms: setup.turns.map((t) => t.ms), usage: setup.usage, calls: calls(setup.rows), replies: setup.rows.filter((r) => r._tag === 'assistant').map((r) => r.text) },
  } : null;
  const result = {
    model_setting: MODEL, set, run, variant, item: item.id, question: item.question, gold: item.gold, old: item.old ?? null, correction: item.correction ?? null, support: item.support ?? null,
    has_answer_turns: set === 'lme' ? item.sessions.map((s) => s.filter((t) => t.has_answer).map((t) => t.text)) : null,
    first_session_user_turns: item.first_session_user_turns ?? null,
    clocks,
    memory_before: before, memory_saved: saved,
    memory_shown: variant === 'A' ? saved : variant === 'C' ? memoCalls(ask.rows).filter(isWake).map((c) => c.output).join('\n') : { facts: saved.facts.filter((f) => !f.replaced_by) },
    nothing_saved: JSON.stringify(before) === JSON.stringify(saved),
    side_files: filesBeforeQuestion,
    attempts,
    teaching_calls: chats.map((c) => calls(c.rows)),
    teaching_replies: chats.map((c) => c.rows.filter((r) => r._tag === 'assistant').map((r) => r.text)),
    answer: assistantText(ask.rows),
    question_calls: calls(ask.rows),
    turn_ms: [...chats, ask].map((c) => c.turns.map((t) => t.ms)),
    usage: [...chats, ask].map((c) => c.usage),
    models: [...new Set([...chats, ask].flatMap((c) => (c.usage?.models ?? []).filter((m) => m.purpose === 'agent').map((m) => m.model)))],
    wall_ms: Date.now() - began,
    optmem,
  };
  await fs.writeFile(done, JSON.stringify(result, null, 2));
  return result;
}

function child(cmd, argv) {
  const p = spawn(cmd, argv, { stdio: ['ignore', 'inherit', 'inherit'] });
  p.on('exit', (code) => { if (!stopping) { console.log(cmd, 'exited', code); process.exit(3); } });
  return p;
}
let stopping = false;
await fs.mkdir(SOCK, { recursive: true });
const helpers = [child(process.execPath, [path.join(HERE, 'proxy.mjs'), path.join(SOCK, 'api.sock')]), child(REMEMBER, ['serve', path.join(SOCK, 'remember.sock')])];
for (const name of ['api.sock', 'remember.sock']) while (!(await fs.stat(path.join(SOCK, name)).then(() => true, () => false))) await pause(100);
await exec('./attn', ['settings', 'set', 'new_chat_model', MODEL]);
const runs = (args.runs ?? 'A1,A2,B1,B2').split(',');
if (runs.some((r) => variantOf(r) === 'C')) {
  const head = (await exec('git', ['-C', path.dirname(OPTMEM), 'rev-parse', 'HEAD'])).stdout.trim();
  const dirty = (await exec('git', ['-C', path.dirname(OPTMEM), 'status', '--porcelain'])).stdout.trim();
  if (head !== OPTMEM_COMMIT || dirty) throw new Error(`${path.dirname(OPTMEM)} is at ${head}${dirty ? ' with changes' : ''}, not ${OPTMEM_COMMIT} unmodified`);
}

const set = args.set;
let items = set === 'letta' ? await lettaItems() : await lmeItems();
if (args.items) items = items.filter((i) => args.items.split(',').includes(i.id));
if (args.limit) items = items.slice(0, Number(args.limit));
const queue = items.flatMap((item) => runs.map((run) => [run, item]));
const concurrency = Number(args.concurrency ?? 4);
let failures = 0;
await Promise.all(Array.from({ length: concurrency }, async () => {
  while (queue.length) {
    const [run, item] = queue.shift();
    const t0 = Date.now();
    try {
      const r = await runTrial(set, run, item);
      console.log(new Date().toISOString(), set, run, item.id, 'done', Math.round((Date.now() - t0) / 1000) + 's', r.nothing_saved ? 'nothing-saved' : 'saved');
    } catch (e) {
      failures++;
      console.log(new Date().toISOString(), set, run, item.id, 'FAILED', e.message);
    }
  }
}));
stopping = true;
for (const p of helpers) p.kill();
process.exit(failures ? 1 : 0);
