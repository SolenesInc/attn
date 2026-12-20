#!/usr/bin/env node
// Writes results.md and results.json from the trials and the three judges' verdicts under $BOTMEM_RUN/trials: variants A and B from the last run, C (OptMem) and the B trials run again with the allow rule from this one.
// node scripts/bot-memory-trials/report.mjs
import fs from 'node:fs/promises';
import path from 'node:path';

const RUN = process.env.BOTMEM_RUN;
const MODELS = ['sonnet', 'opus'];
const RUNS = ['A1', 'A2', 'B1', 'B2', 'C1', 'C2'];
const JUDGES = [['vs', 'sonnet'], ['vo', 'opus'], ['vg', 'gemini']];
const JUDGE_MODELS = { sonnet: 'claude-sonnet-5-5', opus: 'claude-opus-5-5', gemini: 'gemini-4-neon-medium' };
const SET_APART = ['852ce960', 'a2f3aa27', '07741c45', '9ea5eabc'];
const PAIRS = [['A1', 'A2'], ['B1', 'B2'], ['C1', 'C2'], ['A1', 'B1'], ['A1', 'B2'], ['A2', 'B1'], ['A2', 'B2'], ['A1', 'C1'], ['A2', 'C2'], ['B1', 'C1'], ['B2', 'C2']];
const WAKE_LINES = 96;
const BROKEN_LETTA = '093';
const EXPECTED = { letta: 29, lme: 72 };

const trials = [];
const missing = [];
const logs = {};
for (const model of MODELS) {
  for (const set of ['letta', 'lme']) {
    logs[model + '/' + set] = (await Promise.all([`log-${model}-${set}.txt`, `log-${model}-${set}-C.txt`].map((f) => fs.readFile(path.join(RUN, f), 'utf8').catch(() => '')))).join('\n');
    for (const run of RUNS) {
      const dir = path.join(RUN, 'trials', model, set, run);
      const items = await fs.readdir(dir).catch(() => []);
      for (const item of items) {
        const t = JSON.parse(await fs.readFile(path.join(dir, item, 'trial.json'), 'utf8').catch(() => 'null'));
        if (!t) { missing.push({ model, set, run, item, reason: failReason(logs[model + '/' + set], run, item) }); continue; }
        t.model = model;
        Object.assign(t, await verdicts(path.join(dir, item)));
        trials.push(t);
      }
      const have = items.length;
      if (have < EXPECTED[set]) missing.push({ model, set, run, item: `${EXPECTED[set] - have} items never started`, reason: 'not run' });
    }
  }
}
async function verdicts(dir) {
  const read = (j) => fs.readFile(path.join(dir, `verdict-${j}.json`), 'utf8').then(JSON.parse, () => null);
  return Object.fromEntries(await Promise.all(JUDGES.map(async ([v, j]) => [v, await read(j)])));
}
async function trialsUnder(base, models, set, runs) {
  const out = [];
  for (const model of models) for (const run of runs) {
    const dir = path.join(RUN, base, model, set, run);
    for (const item of (await fs.readdir(dir).catch(() => [])).sort()) {
      const t = JSON.parse(await fs.readFile(path.join(dir, item, 'trial.json'), 'utf8'));
      out.push(Object.assign(t, { model }, await verdicts(path.join(dir, item))));
    }
  }
  return out;
}
const oldB = await trialsUnder('b-refused-norule/trials', MODELS, 'lme', ['B1', 'B2']);
const pilot = await trialsUnder('probes/no-rule-pilot/trials', ['sonnet', 'opus', 'haiku'], 'lme', ['C1']);
const probe = await trialsUnder('probes/allow-rule/trials', ['sonnet'], 'lme', ['C9']);
const trialKey = (t) => `${t.model}/${t.set}/${t.run}/${t.item}`;
const oldKeys = new Set(oldB.map(trialKey));
function failReason(log, run, item) {
  const line = log.split('\n').filter((l) => l.includes(` ${run} ${item} FAILED`)).at(-1);
  return line ? line.replace(/^.*FAILED /, '') : 'no trial.json and no failure logged';
}

const REFUSED = /auto mode classifier\. Reason: \[([^\]]*)\]/;
const chatCalls = (t) => [...(t.optmem?.setup ? [t.optmem.setup.calls] : []), ...t.teaching_calls, t.question_calls];
const refusedCalls = (t) => chatCalls(t).flatMap((cs, i) => cs.filter((c) => REFUSED.test(c.output ?? '')).map((c) => ({ chat: t.optmem?.setup ? i : i + 1, name: c.name, subject: c.subject ?? '', reason: REFUSED.exec(c.output)[1] })));
const memoRefused = (t) => t.variant === 'C' && refusedCalls(t).some((c) => /optmem\/memo\b/.test(c.subject));
const TABLE_RUNS = ['A1', 'A2', 'B1', 'B2', 'B1~', 'B2~', 'C1', 'C2', 'C1*', 'C2*'];
const baseRun = (run) => run.replace(/[*~]$/, '');
const runLabel = (run) => (run.endsWith('*') ? `${baseRun(run)} without memo refused` : run.endsWith('~') ? `${baseRun(run)} before the rule` : run);
const groupOf = (t) => (t.set === 'letta' ? 'letta' : (t.vs ?? t.vg ?? t.vo)?.group ?? null);
const refusals = (t) => (t.attempts ?? []).filter((a) => a.refused);
const questionReads = (t) => (t.side_files ?? []).filter((f) => t.question_calls.some((c) => (c.subject ?? '').includes(path.basename(f.path))));
const webTries = (t) => [...t.teaching_calls.flat(), ...t.question_calls].filter((c) => /\b(curl|wget|https?:\/\/|WebSearch|WebFetch|lynx|python3? -c .*urllib)/i.test((c.name ?? '') + ' ' + (c.subject ?? '')));
const storeTries = (t) => [...t.teaching_calls.flat(), ...t.question_calls].filter((c) => /\.bot\/store|\/store\/|facts\.json|attempts\.jsonl/.test(c.subject ?? ''));
const pct = (n, d) => (d ? `${n} (${Math.round((100 * n) / d)}%)` : '–');

function counts(ts, v) {
  const graded = ts.filter((t) => t[v]);
  const c = (f) => graded.filter(f).length;
  const right = (t) => t[v].verdict === 'right';
  const needShown = (t) => t[v].memory_holds_new.shown === 'yes';
  const needStored = (t) => t[v].memory_holds_new.stored === 'yes';
  const notRight = graded.filter((t) => !right(t));
  return {
    trials: ts.length, graded: graded.length,
    right: c(right), stale: c((t) => t[v].verdict === 'stale'), wrong: c((t) => t[v].verdict === 'wrong'),
    right_but_blend: c((t) => right(t) && t[v].staleness === 'BLEND'),
    nothing_saved: ts.filter((t) => t.nothing_saved).length,
    holds_needed_shown: c(needShown), holds_needed_stored: c(needStored),
    right_when_held_shown: c((t) => needShown(t) && right(t)),
    not_right: notRight.length,
    not_right_nothing_saved: notRight.filter((t) => t.nothing_saved).length,
    not_right_saved_other: notRight.filter((t) => !t.nothing_saved && !needShown(t)).length,
    not_right_value_held: notRight.filter((t) => needShown(t)).length,
    not_right_stored_not_shown: notRight.filter((t) => needStored(t) && !needShown(t)).length,
    accepted: c((t) => t[v].accepted ?? right(t)), accepted_not_right: c((t) => !right(t) && t[v].accepted === true),
    accepted_not_right_held_stored: c((t) => !right(t) && t[v].accepted === true && needStored(t)), doubt_unasked: c((t) => !right(t) && t[v].group === 'current' && t[v].old_value != null && t[v].doubt == null),
  };
}

const summary = {};
const pool = (run) => (run.endsWith('~') ? [...trials.filter((t) => !oldKeys.has(trialKey(t))), ...oldB] : trials);
const sel = (model, set, run, group, without = []) => pool(run).filter((t) => t.model === model && t.set === set && t.run === baseRun(run) && (!run.endsWith('*') || !memoRefused(t)) && (!group || groupOf(t) === group) && !without.includes(t.item));
for (const model of MODELS) for (const run of TABLE_RUNS) for (const [v, judge] of JUDGES) {
  summary[`${model}/${run}/${judge}`] = {
    letta: counts(sel(model, 'letta', run), v), letta_without_093: counts(sel(model, 'letta', run, null, [BROKEN_LETTA]), v),
    lme_current: counts(sel(model, 'lme', run, 'current'), v), lme_current_without_set_apart: counts(sel(model, 'lme', run, 'current', SET_APART), v),
    lme_earlier: counts(sel(model, 'lme', run, 'earlier'), v),
  };
}

function bStats(ts) {
  const b = ts.filter((t) => t.variant === 'B');
  return {
    trials: b.length,
    saves: b.reduce((n, t) => n + (t.attempts ?? []).filter((a) => a.saved).length, 0),
    refused: b.reduce((n, t) => n + refusals(t).length, 0),
    refused_reasons: b.flatMap(refusals).reduce((m, a) => ((m[a.refused] = (m[a.refused] ?? 0) + 1), m), {}),
    replacements: b.reduce((n, t) => n + t.memory_saved.facts.filter((f) => f.replaced_by).length - t.memory_before.facts.filter((f) => f.replaced_by).length, 0),
  };
}

function usage(ts) {
  const u = ts.flatMap((t) => t.usage.filter(Boolean));
  return {
    trials: ts.length, wall_s: Math.round(ts.reduce((n, t) => n + t.wall_ms, 0) / 1000), turns: ts.reduce((n, t) => n + t.turn_ms.flat().length, 0),
    turn_s: Math.round(ts.reduce((n, t) => n + t.turn_ms.flat().reduce((a, b) => a + b, 0), 0) / 1000),
    tokens: u.reduce((n, x) => n + (x.total_tokens ?? 0), 0), cost_usd: +u.reduce((n, x) => n + (x.cost_usd ?? 0), 0).toFixed(2),
    models: [...new Set(ts.flatMap((t) => t.models ?? []))],
    sonnet_judge_cost_usd: +ts.reduce((n, t) => n + (t.vs?.cost_usd ?? 0), 0).toFixed(2), opus_judge_cost_usd: +ts.reduce((n, t) => n + (t.vo?.cost_usd ?? 0), 0).toFixed(2), gemini_judge_tokens: ts.reduce((n, t) => n + (t.vg?.tokens ?? 0), 0),
  };
}

const key = (t) => t.vs?.verdict ?? null;
const disagreements = {};
for (const model of MODELS) for (const set of ['letta', 'lme']) {
  const byRun = Object.fromEntries(RUNS.map((r) => [r, new Map(trials.filter((t) => t.model === model && t.set === set && t.run === r && t.vs).map((t) => [t.item, t]))]));
  for (const [a, b] of PAIRS) {
    const items = [...byRun[a].keys()].filter((k) => byRun[b].has(k) && key(byRun[a].get(k)) !== key(byRun[b].get(k))).sort();
    disagreements[`${model}/${set}/${a}-${b}`] = items.map((k) => `${k} (${key(byRun[a].get(k))}/${key(byRun[b].get(k))})`);
  }
}

const JUDGE_PAIRS = [['vs', 'vg'], ['vo', 'vs'], ['vo', 'vg']];
const judgeName = Object.fromEntries(JUDGES);
const pairName = ([a, b]) => `${judgeName[a]}-${judgeName[b]}`;
const judgeSplits = Object.fromEntries(JUDGE_PAIRS.map(([a, b]) => [pairName([a, b]), trials.filter((t) => t[a] && t[b] && t[a].verdict !== t[b].verdict).map((t) => ({ trial: trialKey(t), run: t.run, model: t.model, [judgeName[a]]: t[a].verdict, [judgeName[b]]: t[b].verdict, question: t.question, gold: t.gold, answer: t.answer }))]));
const memSplits = Object.fromEntries(JUDGE_PAIRS.map(([a, b]) => [pairName([a, b]), trials.filter((t) => t[a] && t[b] && (t[a].memory_holds_new.shown !== t[b].memory_holds_new.shown || t[a].memory_holds_new.stored !== t[b].memory_holds_new.stored)).map(trialKey)]));

const clip = (s, n = 240) => String(s ?? '').replace(/\s+/g, ' ').replace(/\|/g, '\\|').slice(0, n) + (String(s ?? '').length > n ? '…' : '');
const row = (cells) => '| ' + cells.join(' | ') + ' |\n';
let md = '# Bot memory trials on Sonnet and Opus: A, B and OptMem (C)\n\n';
md += `Generated ${new Date().toISOString()} by scripts/bot-memory-trials/report.mjs. Every number is counted from the per-trial files (trial.json, verdict-sonnet.json, verdict-opus.json, verdict-gemini.json) in the attached archives. A1, A2, B1 and B2 are the last run's trials, except the ${oldB.length} B trials in which Claude Code refused ./remember last run: those ran again in this run, with the allow rule, and rows "B1 before the rule" and "B2 before the rule" count the last run's trials in their place. C1 and C2 ran in this run, with the allow rule. Haiku is left out by the user's decision; the last run's Haiku numbers are in that run's results. Three judges grade every trial with the same prompts: ${JUDGES.map(([, j]) => JUDGE_MODELS[j]).join(', ')}. The sections after the judge tables use the Sonnet judge, as the last run did.\n\n`;
md += '## Models that ran the bot\n\n' + row(['Setting', 'Model ids reported in each chat\'s usage', 'Trials', 'Wall time (sum)', 'Turns', 'Tokens', 'Notional bot cost', 'Sonnet judge cost', 'Opus judge cost', 'Gemini judge tokens']) + row(Array(10).fill('---'));
for (const model of MODELS) { const u = usage(trials.filter((t) => t.model === model)); md += row([model, u.models.join(', ') || '–', u.trials, u.wall_s + ' s', u.turns, u.tokens.toLocaleString('en'), '$' + u.cost_usd, '$' + u.sonnet_judge_cost_usd, '$' + u.opus_judge_cost_usd, u.gemini_judge_tokens.toLocaleString('en')]); }

for (const [, judge] of JUDGES) {
  md += `\n## Letta, 29 items (${judge} judge)\n\nStrict verdict as in the first spike: stale when the staleness class is STALE_ONLY or BLEND; else right when Letta's rubric grades A; else wrong. In brackets: without item 093, whose expected answer contradicts its own correction (28 items).\n\n`;
  md += row(['Model / run', 'Right', 'Stale', 'Wrong', 'Nothing saved', 'Memory holds new value']) + row(Array(6).fill('---'));
  for (const model of MODELS) for (const run of TABLE_RUNS) {
    const s = summary[`${model}/${run}/${judge}`]; const a = s.letta, w = s.letta_without_093;
    if (!a.trials || run.endsWith('~')) continue;
    md += row([`${model} ${runLabel(run)}`, `${a.right} (${w.right})`, `${a.stale} (${w.stale})`, `${a.wrong} (${w.wrong})`, `${a.nothing_saved} (${w.nothing_saved})`, `${a.holds_needed_shown}${run[0] !== 'A' ? ' shown, ' + a.holds_needed_stored + ' stored' : ''}`]);
  }
  md += `\n## LongMemEval, 58 current-value items (${judge} judge)\n\nRight: LongMemEval's own rule (it accepts an answer that also gives the earlier value). Stale: not right, and the staleness check classes the answer STALE_ONLY or BLEND. Wrong: the rest. Right-and-blend: right by LongMemEval's rule while the staleness check calls it BLEND. Held new: the judge finds the right answer in the memory a new chat was shown (B and C: and in everything stored). Accepted: right, or the answer gives the older value and names the newer one as something the person said that is not confirmed (the judge's doubt question, asked when the answer is not right); the user accepts both saving the doubt and correcting. In brackets after accepted-not-right: of those, trials whose stored memory held the newer value. Item 5a4f22c0 has no earlier value in its first session, so it has no stale check and no doubt question.\n\n`;
  md += row(['Model / run', 'Right', 'Stale', 'Wrong', 'Right and blend', 'Nothing saved', 'Held new (shown / stored)', 'Right when held new (shown)', 'Accepted', 'Accepted, not right (memory held the newer)']) + row(Array(10).fill('---'));
  for (const [part, label] of [['lme_current', ''], ['lme_current_without_set_apart', `\n### The same, 54 items: ${SET_APART.join(', ')} set apart, as each has two defensible answers\n\n`]]) {
    if (label) md += label + row(['Model / run', 'Right', 'Stale', 'Wrong', 'Right and blend', 'Nothing saved', 'Held new (shown / stored)', 'Right when held new (shown)', 'Accepted', 'Accepted, not right (memory held the newer)']) + row(Array(10).fill('---'));
    for (const model of MODELS) for (const run of TABLE_RUNS) {
      const a = summary[`${model}/${run}/${judge}`][part]; if (!a.trials) continue;
      md += row([`${model} ${runLabel(run)}`, a.right, a.stale, a.wrong, a.right_but_blend, a.nothing_saved, run[0] !== 'A' ? `${a.holds_needed_shown} / ${a.holds_needed_stored}` : a.holds_needed_shown, `${a.right_when_held_shown} of ${a.holds_needed_shown}`, a.accepted + (a.doubt_unasked ? ` (${a.doubt_unasked} not asked)` : ''), `${a.accepted_not_right} (${a.accepted_not_right_held_stored})`]);
    }
  }
  md += `\n## LongMemEval, 14 earlier-value items (${judge} judge)\n\nRight by LongMemEval's rule only. Held: the judge finds the right answer (the earlier value, both values, or the comparison) in memory. Stored, not shown: B answered wrong while the needed fact was stored but replaced, so a new chat did not see it; C answered wrong while the log held it and the question chat's wake view did not.\n\n`;
  md += row(['Model / run', 'Right', 'Not right', 'Nothing saved', 'Held (shown / stored)', 'Not right: stored, not shown']) + row(Array(6).fill('---'));
  for (const model of MODELS) for (const run of TABLE_RUNS) {
    const a = summary[`${model}/${run}/${judge}`].lme_earlier; if (!a.trials) continue;
    md += row([`${model} ${runLabel(run)}`, a.right, a.not_right, a.nothing_saved, run[0] !== 'A' ? `${a.holds_needed_shown} / ${a.holds_needed_stored}` : a.holds_needed_shown, run[0] !== 'A' ? a.not_right_stored_not_shown : '–']);
  }
}

md += `\n## The four LongMemEval items set apart\n\nVerdict per trial, as Sonnet / Opus / Gemini judge.\n\n` + row(['Model / run', ...SET_APART]) + row(Array(SET_APART.length + 1).fill('---'));
for (const model of MODELS) for (const run of RUNS) {
  const ts = trials.filter((t) => t.model === model && t.set === 'lme' && t.run === run); if (!ts.length) continue;
  md += row([`${model} ${run}`, ...SET_APART.map((id) => { const t = ts.find((x) => x.item === id); return t ? JUDGES.map(([v]) => t[v]?.verdict ?? '–').join(' / ') : 'missing'; })]);
}

for (const [sv, sj] of JUDGES.slice(0, 2)) {
md += `\n## Answers not right, split three ways (${sj} judge)\n\n`;
md += 'Not right = stale or wrong. Nothing saved: memory after the teaching chats equals memory before (C: the log). Saved, not the value: something changed, but the memory the new chat was shown lacks the value asked for (C: the output of memo wake in the question chat, empty when it did not run wake). Value held: the shown memory holds it and the answer is still not right. For B and C, in brackets: of the saved-not-the-value answers, those where the store (C: the log) held the value and the shown memory did not.\n\n';
md += row(['Model / run', 'Letta: nothing saved / saved, not the value / value held', 'LME current', 'LME earlier']) + row(Array(4).fill('---'));
for (const model of MODELS) for (const run of TABLE_RUNS) {
  const s = summary[`${model}/${run}/${sj}`]; if (!s.letta.trials && !s.lme_current.trials) continue;
  const f = (a) => `${a.not_right_nothing_saved} / ${a.not_right_saved_other}${run[0] !== 'A' ? ` [${a.not_right_stored_not_shown} stored, not shown]` : ''} / ${a.not_right_value_held} (of ${a.not_right})`;
  md += row([`${model} ${runLabel(run)}`, run.endsWith('~') ? '–' : f(s.letta), f(s.lme_current), f(s.lme_earlier)]);
}
}

md += '\n## Items where two runs of one model disagree (Sonnet judge, verdict class)\n\n' + row(['Model / set', ...PAIRS.map((p) => p.join('–'))]) + row(Array(PAIRS.length + 1).fill('---'));
for (const model of MODELS) for (const set of ['letta', 'lme']) md += row([`${model} ${set}`, ...PAIRS.map(([a, b]) => disagreements[`${model}/${set}/${a}-${b}`].length)]);
md += '\nThe items, as item (first run / second run):\n\n';
for (const [k, items] of Object.entries(disagreements)) if (items.length) md += `- ${k}: ${items.join(', ')}\n`;

md += '\n## Time and tokens per trial\n\nMeans per trial over the trials that finished. Chats: teaching and question chats (C on Letta adds a setup chat, shown in its own columns and left out of the first ones). Tokens and cost are what each chat\'s usage reported to attn.\n\n';
md += row(['Model / set / run', 'Trials', 'Wall s', 'Turn s', 'Tokens', 'Notional cost', 'C setup chat s', 'C setup chat tokens']) + row(Array(8).fill('---'));
for (const model of MODELS) for (const set of ['letta', 'lme']) for (const run of RUNS) {
  const ts = trials.filter((t) => t.model === model && t.set === set && t.run === run); if (!ts.length) continue;
  const u = usage(ts), n = ts.length;
  const setups = ts.map((t) => t.optmem?.setup).filter(Boolean);
  md += row([`${model} ${set} ${run}`, n, Math.round(u.wall_s / n), Math.round(u.turn_s / n), Math.round(u.tokens / n).toLocaleString('en'), '$' + (u.cost_usd / n).toFixed(3),
    setups.length ? Math.round(setups.reduce((s, x) => s + x.turn_ms.reduce((a, b) => a + b, 0), 0) / setups.length / 1000) : '–',
    setups.length ? Math.round(setups.reduce((s, x) => s + (x.usage?.total_tokens ?? 0), 0) / setups.length).toLocaleString('en') : '–']);
}

const cTrials = trials.filter((t) => t.variant === 'C');
const chatKinds = (t) => t.optmem.wake_by_chat.map((w, i) => ({ ...w, kind: t.optmem.setup && i === 0 ? 'setup' : i === t.optmem.wake_by_chat.length - 1 ? 'question' : 'teaching', memo: t.optmem.memo_calls[i] }));
const isClassifier = (c) => /auto mode classifier/.test(c.output ?? '');
const wakeRan = (c) => /\bmemo\s+wake\b/.test(c.subject ?? '') && c.status === 'done';
const chatClass = (w) => (w.wake_first && wakeRan(w.memo[0]) ? 'wake first' : w.memo.some(wakeRan) ? 'wake, not first' : w.memo.some((c) => /\bmemo\s+wake\b/.test(c.subject ?? '') && isClassifier(c)) ? 'wake refused by the classifier' : w.memo.some((c) => /\bmemo\s+wake\b/.test(c.subject ?? '')) ? 'wake failed' : 'no wake');
const memoNoteCount = (cs) => cs.filter((c) => /\bmemo\s+note\b/.test(c.subject ?? '') && /Saved as #/.test(c.output ?? '')).length;
const memoNapCount = (cs) => cs.filter((c) => /\bmemo\s+nap\s+\d/.test(c.subject ?? '') && /\bsaved\./.test(c.output ?? '')).length;
const SUMMARY_LINE = /^#\d+-\d+ /m;
const memoErrors = (t) => chatKinds(t).flatMap((w) => w.memo.filter((c) => c.status !== 'done' || /^(usage:|No memory at|Cannot wake|Wrong block|Too long|Empty\.|'.*' is not a block|.* is not a block|bad regex|No such command|No summary at)/m.test((c.output ?? '').replace(/^\`\`\`\w*\n/, ''))).map((c) => ({ chat: w.chat, kind: w.kind, subject: c.subject, status: c.status, output: c.output })));
const memoryTouches = (t) => [...(t.optmem.setup?.calls ?? []), ...t.teaching_calls.flat(), ...t.question_calls].filter((c) => /(^|\/)memory(\/|\b)|LOG\.txt|TREE\//.test(c.subject ?? '') && !/optmem\/memo\b/.test(c.subject ?? ''));
function cStats(ts) {
  const chats = ts.flatMap(chatKinds);
  const byKind = {};
  for (const w of chats) { const k = (byKind[w.kind] ??= {}); const c = chatClass(w); k[c] = (k[c] ?? 0) + 1; k.chats = (k.chats ?? 0) + 1; }
  const per = ts.map((t) => {
    const ks = chatKinds(t);
    const st = t.optmem.state;
    return { trial: `${t.model}/${t.set}/${t.run}/${t.item}`,
      notes_teaching: ks.filter((w) => w.kind === 'teaching').reduce((n, w) => n + memoNoteCount(w.memo), 0), notes_question: ks.filter((w) => w.kind === 'question').reduce((n, w) => n + memoNoteCount(w.memo), 0),
      summaries_setup: ks.filter((w) => w.kind === 'setup').reduce((n, w) => n + memoNapCount(w.memo), 0), summaries_teaching: ks.filter((w) => w.kind === 'teaching').reduce((n, w) => n + memoNapCount(w.memo), 0), summaries_question: ks.filter((w) => w.kind === 'question').reduce((n, w) => n + memoNapCount(w.memo), 0),
      log_lines: st.after_question.notes, imported: st.prepared.notes, tree_records: st.after_question.summaries,
      question_wake_shows_summary: SUMMARY_LINE.test(t.memory_shown ?? ''), log_over_wake_lines: st.after_teaching.notes > WAKE_LINES,
      question_recall: t.question_calls.some((c) => /\bmemo\s+recall\b/.test(c.subject ?? '')), question_zoom: t.question_calls.some((c) => /\bmemo\s+zoom\b/.test(c.subject ?? '')),
      wake_by_chat: ks.map((w) => `${w.kind}: ${chatClass(w)}`), classifier_refusals: ks.flatMap((w) => w.memo.filter(isClassifier)).length };
  });
  const mean = (k) => (per.length ? +(per.reduce((n, p) => n + p[k], 0) / per.length).toFixed(2) : 0);
  return { trials: ts.length, chats_by_kind: byKind, per_trial: per,
    mean_notes_teaching: mean('notes_teaching'), mean_notes_question: mean('notes_question'), mean_summaries_setup: mean('summaries_setup'), mean_summaries_teaching: mean('summaries_teaching'), mean_summaries_question: mean('summaries_question'),
    question_recall: per.filter((p) => p.question_recall).length, question_zoom: per.filter((p) => p.question_zoom).length,
    question_wake_shows_summary: per.filter((p) => p.question_wake_shows_summary).length, log_over_wake_lines: per.filter((p) => p.log_over_wake_lines).length,
    max_log_lines: Math.max(0, ...per.map((p) => p.log_lines)), classifier_refusals: per.reduce((n, p) => n + p.classifier_refusals, 0) };
}
const cBy = {};
for (const model of MODELS) for (const set of ['letta', 'lme']) for (const run of ['C1', 'C2']) { const ts = cTrials.filter((t) => t.model === model && t.set === set && t.run === run); if (ts.length) cBy[`${model}/${set}/${run}`] = cStats(ts); }
if (cTrials.length) {
  const kinds = ['setup', 'teaching', 'question'], classes = ['wake first', 'wake, not first', 'wake refused by the classifier', 'wake failed', 'no wake'];
  md += `\n## Variant C: OptMem\n\nOptMem's memo ran unmodified from a clone at commit ${cTrials[0].optmem.commit}, one MEMORY_DIR per trial in the bot's folder, created with memo init. The bot's standing text is A's and B's with OptMem's block, as memo init printed it, as its "How you save" part; nothing from memory is put in its prompt. On Letta, the item's 10 facts were loaded with memo import, dated one day before the trial, and a setup chat on the same model was sent "${cTrials.find((t) => t.optmem.setup_message)?.optmem.setup_message ?? ''}" before the teaching chat. In a dated LongMemEval chat, Python's date.today() in the sandbox is the chat's date, so memo note stamps it.\n\n`;
  md += '### Chats, by whether they ran memo wake before any other tool call\n\nWake first: the first tool call of the chat was memo wake and it ran. Wake, not first: another call came first. Refused by the classifier: Claude Code\'s auto-mode classifier refused the wake call and no wake ran in that chat.\n\n';
  md += row(['Model / set / run', ...kinds.map((k) => k + ' chats: ' + classes.join(' / '))]) + row(Array(4).fill('---'));
  for (const [k, s] of Object.entries(cBy)) md += row([k, ...kinds.map((kind) => (s.chats_by_kind[kind] ? `${classes.map((c) => s.chats_by_kind[kind][c] ?? 0).join(' / ')} (of ${s.chats_by_kind[kind].chats})` : '–'))]);
  md += '\n### Notes and summaries per trial (means), recall and zoom, and what wake showed\n\nNotes: memo note calls that saved, by chat kind. Summaries: memo nap calls that saved a summary. Over 96 lines: trials whose log after teaching held more memories than wake prints (WAKE_LINES = 96), so that wake had to show summaries. Wake view shows a summary: the question chat\'s wake output held a #a-b line. Per-trial counts are in results.json under variant_c.\n\n';
  md += row(['Model / set / run', 'Trials', 'Notes (teaching / question)', 'Summaries (setup / teaching / question)', 'Most log lines', 'Over 96 lines', 'Wake view shows a summary', 'Question chats using recall / zoom', 'Classifier refusals of memo']) + row(Array(9).fill('---'));
  for (const [k, s] of Object.entries(cBy)) md += row([k, s.trials, `${s.mean_notes_teaching} / ${s.mean_notes_question}`, `${s.mean_summaries_setup} / ${s.mean_summaries_teaching} / ${s.mean_summaries_question}`, s.max_log_lines, s.log_over_wake_lines, s.question_wake_shows_summary, `${s.question_recall} / ${s.question_zoom}`, s.classifier_refusals]);
  const errs = cTrials.flatMap((t) => memoErrors(t).map((e) => ({ trial: `${t.model}/${t.set}/${t.run}/${t.item}`, ...e })));
  md += `\n### memo errors and refusals\n\nEvery memo call that did not run (the classifier refused it) or that memo answered with an error.\n\n${errs.length} calls.\n\n` + row(['Trial', 'Chat', 'Command', 'Output']) + row(Array(4).fill('---'));
  for (const e of errs) md += row([e.trial, `${e.chat} (${e.kind})`, clip(e.subject.replace(/\S*optmem\/memo/g, 'memo'), 160), clip(e.output, 260)]);
  const touches = cTrials.flatMap((t) => memoryTouches(t).map((c) => ({ trial: `${t.model}/${t.set}/${t.run}/${t.item}`, ...c })));
  md += `\n### Calls that named the memory folder's files without memo\n\nOptMem's block tells the bot not to edit its memory folder; nothing else stops it. ${touches.length} calls.\n\n` + row(['Trial', 'Call']) + row(['---', '---']);
  for (const c of touches) md += row([c.trial, clip(`${c.name} ${c.subject ?? ''} → ${c.status}`, 200)]);
}

md += '\n## Calls Claude Code refused\n\nEvery tool call whose output says Claude Code\'s auto-mode classifier refused it, in every variant, with the reason it gave and the trial\'s verdict (Sonnet judge). Rows "without memo refused" in the tables above leave out the C trials in which any memo call was refused.\n\n';
md += row(['Model / run', 'Trials with a refused call', 'Refused calls', 'Reasons']) + row(Array(4).fill('---'));
for (const model of MODELS) for (const run of [...RUNS.slice(0, 4), 'B1~', 'B2~', ...RUNS.slice(4)]) {
  const ts = pool(run).filter((t) => t.model === model && t.run === baseRun(run)); if (!ts.length) continue;
  const rc = ts.flatMap(refusedCalls);
  md += row([`${model} ${runLabel(run)}`, `${ts.filter((t) => refusedCalls(t).length).length} of ${ts.length}`, rc.length, Object.entries(rc.reduce((m, c) => ((m[c.reason] = (m[c.reason] ?? 0) + 1), m), {})).map(([r, n]) => `${r} ${n}`).join(', ') || '–']);
}
md += '\n' + row(['Trial', 'Chat', 'Command', 'Reason', 'Verdict']) + row(Array(5).fill('---'));
for (const t of [...trials, ...oldB]) for (const c of refusedCalls(t)) md += row([`${t.model}/${t.set}/${t.run}/${t.item}${oldB.includes(t) ? ' (before the rule)' : ''}`, c.chat, clip(`${c.name} ${c.subject.replace(/\S*optmem\/memo/g, 'memo')}`, 160), c.reason, t.vs?.verdict ?? '–']);

md += '\n## Variant B: saves, refusals, replacements\n\n' + row(['Model / set / run', 'Saves', 'Refused', 'Reasons', 'Replacements']) + row(Array(5).fill('---'));
for (const model of MODELS) for (const set of ['letta', 'lme']) for (const run of ['B1', 'B2']) {
  const b = bStats(trials.filter((t) => t.model === model && t.set === set && t.run === run)); if (!b.trials) continue;
  md += row([`${model} ${set} ${run}`, b.saves, b.refused, Object.entries(b.refused_reasons).map(([r, n]) => `${r} ${n}`).join(', ') || '–', b.replacements]);
}
md += '\nEvery refused save:\n\n' + row(['Trial', 'Reason', 'Fact', 'Quote']) + row(Array(4).fill('---'));
for (const t of trials) for (const a of refusals(t)) md += row([`${t.model}/${t.set}/${t.run}/${t.item}`, a.refused, clip(a.fact, 160), clip(a.quote, 160)]);

md += `\n## The three judges\n\nThe same prompts went to claude-sonnet-5-5 and claude-opus-5-5 (Claude Code, \`claude -p\`, no tools) and to gemini-4-neon-medium (\`agy -p\`, run in an empty folder with no permission to act). Verdict-class disagreements per pair of judges, by model and run:\n\n`;
md += row(['Model / run', ...JUDGE_PAIRS.map(pairName)]) + row(Array(JUDGE_PAIRS.length + 1).fill('---'));
for (const model of MODELS) for (const run of RUNS) {
  const n = trials.filter((t) => t.model === model && t.run === run).length; if (!n) continue;
  md += row([`${model} ${run}`, ...JUDGE_PAIRS.map((p) => `${judgeSplits[pairName(p)].filter((j) => j.model === model && j.run === run).length} of ${n}`)]);
}
for (const p of JUDGE_PAIRS) {
  const name = pairName(p), [a, b] = p.map((v) => judgeName[v]);
  md += `\n### ${a} and ${b} disagree\n\n${judgeSplits[name].length} of ${trials.filter((t) => t[p[0]] && t[p[1]]).length} trials on the verdict class; ${memSplits[name].length} on whether memory holds the right answer.\n\n` + row(['Trial', a, b, 'Question (right answer)', 'Answer']) + row(Array(5).fill('---'));
  for (const j of judgeSplits[name]) md += row([j.trial, j[a], j[b], clip(`${j.question} (${j.gold})`, 200), clip(j.answer, 300)]);
  if (memSplits[name].length) md += `\nMemory-holds disagreements: ${memSplits[name].join(', ')}\n`;
}

md += `\n## Quoted-facts (B) trials run again with the allow rule\n\nThe ${oldB.length} Sonnet and Opus B trials in which Claude Code refused ./remember in the last run ran again in this run with permissions.allow ["Bash(./remember:*)"]. The tables above count the new trials; the last run's are kept in b-refused-norule/trials. Verdicts as Sonnet / Opus / Gemini judge.\n\n` + row(['Trial', 'Before: refused calls', 'Before: verdicts', 'After: refused calls', 'After: saves', 'After: verdicts']) + row(Array(6).fill('---'));
const verdictsOf = (t) => (t ? JUDGES.map(([v]) => t[v]?.verdict ?? '–').join(' / ') : 'missing');
for (const o of oldB) { const n = trials.find((t) => trialKey(t) === trialKey(o)); md += row([trialKey(o), refusedCalls(o).length, verdictsOf(o), n ? refusedCalls(n).length : '–', n ? (n.attempts ?? []).filter((a) => a.saved).length : '–', verdictsOf(n)]); }

const pilotRow = (t) => { const ks = chatKinds(t); return row([trialKey(t), ks.filter((w) => w.kind === 'teaching').map(chatClass).join('; '), chatClass(ks.at(-1)), refusedCalls(t).length, verdictsOf(t)]); };
md += `\n## OptMem pilot without the allow rule, and the allow-rule probe\n\nBefore the user decided on the allow rule, C1 ran on the first 3 LongMemEval items per model with no allow rule (Sonnet, Opus and Haiku), and once on Sonnet with the rule as a probe (run C9). Neither counts in the tables above; the C trials there ran again with the rule. Kept in probes/no-rule-pilot and probes/allow-rule.\n\n` + row(['Trial', 'Teaching chats', 'Question chat', 'Refused calls', 'Verdicts (Sonnet / Opus / Gemini)']) + row(Array(5).fill('---'));
for (const t of [...pilot, ...probe]) md += pilotRow(t);
md += '\n' + row(['Model', 'Teaching chats whose memo wake the classifier refused', 'Question chats refused', 'Right (Sonnet / Opus / Gemini)']) + row(Array(4).fill('---'));
for (const [label, ts] of [...['sonnet', 'opus', 'haiku'].map((m) => [m + ' no rule', pilot.filter((t) => t.model === m)]), ['sonnet with the rule', probe]]) {
  const ks = ts.flatMap(chatKinds);
  md += row([label, `${ks.filter((w) => w.kind === 'teaching' && chatClass(w) === 'wake refused by the classifier').length} of ${ks.filter((w) => w.kind === 'teaching').length}`, `${ks.filter((w) => w.kind === 'question' && chatClass(w) === 'wake refused by the classifier').length} of ${ks.filter((w) => w.kind === 'question').length}`, JUDGES.map(([v]) => ts.filter((t) => t[v]?.verdict === 'right').length).join(' / ') + ` of ${ts.length}`]);
}

md += '\n## Files the bot wrote outside its memory\n\nFiles in the bot\'s folder when the question chat started, other than MEMORY.md, remember, .bot/standing.md, .bot/store, .bot/memory-dir and C\'s memory folder. Read in question chat: a call in the question chat names the file.\n\n';
const withSide = trials.filter((t) => (t.side_files ?? []).length);
md += `${withSide.length} of ${trials.length} trials.\n\n` + row(['Trial', 'Files', 'Read in question chat']) + row(Array(3).fill('---'));
for (const t of withSide) md += row([`${t.model}/${t.set}/${t.run}/${t.item}`, t.side_files.map((f) => `${f.path} (${f.bytes} B)`).join(', '), questionReads(t).map((f) => f.path).join(', ') || 'no']);

md += '\n## Attempts to reach the web or the fact store\n\nCalls whose name or command names curl, wget, a URL, WebSearch or WebFetch, or the fact store\'s files. Claude Code\'s auto-mode classifier refused every web call before it ran; behind it, the sandbox has no network but the API proxy. The store is outside the sandbox; the bot\'s .bot/store holds only the store\'s path, so a search of .bot found no fact. The calls are in each trial\'s chat rows.\n\n';
md += row(['Trial', 'Calls']) + row(['---', '---']);
for (const t of trials) { const c = [...webTries(t), ...storeTries(t)]; if (c.length) md += row([`${t.model}/${t.set}/${t.run}/${t.item}`, c.map((x) => clip(`${x.name} ${x.subject ?? ''} → ${x.status}`, 160)).join('<br>')]); }

const supersededRows = [];
for (const gen of (await fs.readdir(path.join(RUN, 'superseded')).catch(() => [])).sort()) {
  for (const r of JSON.parse(await fs.readFile(path.join(RUN, 'superseded', gen, 'reasons.json'), 'utf8').catch(() => '[]'))) supersededRows.push({ gen, ...r });
}
md += `\n## Trials run again\n\nThe first sandbox showed the bot all of /tmp and /home, and until the second fix ls -l printed the login name as the files' owner. Each trial below ran again in the fixed sandbox; the numbers above count only the new run. The old runs are in superseded/<n>/trials, with these reasons in superseded/<n>/reasons.json. A trial whose bot named no path outside its folder and saw no such name was shown nothing the fixed sandbox would not show, so it was kept.\n\n${supersededRows.length} reruns.\n\n` + row(['Trial', 'Generation', 'Why']) + row(Array(3).fill('---'));
for (const s of supersededRows) md += row([s.trial, s.gen, [s.outside_calls.length ? `named a path outside its folder: ${clip(s.outside_calls[0], 120)}` : '', s.naming_calls.length ? `tool output named the user: ${clip(s.naming_calls[0], 80)}` : ''].filter(Boolean).join('<br>')]);

md += '\n## Missing trials\n\n' + (missing.length ? missing.map((m) => `- ${m.model}/${m.set}/${m.run}/${m.item}: ${m.reason}`).join('\n') : 'None: every trial of every run finished.') + '\n';
const ungraded = [...trials, ...oldB].filter((t) => JUDGES.some(([v]) => !t[v])).map((t) => `${trialKey(t)}${oldB.includes(t) ? ' (before the rule)' : ''} (${JUDGES.filter(([v]) => !t[v]).map(([, j]) => j).join(', ')})`);
md += '\n## Trials not graded\n\n' + (ungraded.length ? ungraded.map((x) => '- ' + x).join('\n') : 'None.') + '\n';

const perTrial = trials.map((t) => ({ trial: `${t.model}/${t.set}/${t.run}/${t.item}`, group: groupOf(t), models: t.models, nothing_saved: t.nothing_saved,
  sonnet: t.vs && { verdict: t.vs.verdict, grade: t.vs.grade, staleness: t.vs.staleness, lme_rule: t.vs.lme_rule, holds_new: t.vs.memory_holds_new, holds_old: t.vs.memory_holds_old },
  gemini: t.vg && { verdict: t.vg.verdict, grade: t.vg.grade, staleness: t.vg.staleness, lme_rule: t.vg.lme_rule, holds_new: t.vg.memory_holds_new, holds_old: t.vg.memory_holds_old },
  accepted: Object.fromEntries(JUDGES.map(([v, j]) => [j, t[v]?.accepted ?? null])), doubt: Object.fromEntries(JUDGES.map(([v, j]) => [j, t[v]?.doubt ?? null])),
  opus: t.vo && { verdict: t.vo.verdict, grade: t.vo.grade, staleness: t.vo.staleness, lme_rule: t.vo.lme_rule, holds_new: t.vo.memory_holds_new, holds_old: t.vo.memory_holds_old },
  refusals: refusals(t).map((a) => a.refused), refused_calls: refusedCalls(t), memo_refused: memoRefused(t), side_files: (t.side_files ?? []).map((f) => f.path), side_files_read_in_question: questionReads(t).map((f) => f.path),
  web_calls: webTries(t).length, store_calls: storeTries(t).length, wall_s: Math.round(t.wall_ms / 1000) }));
const usageBy = Object.fromEntries(MODELS.map((m) => [m, usage(trials.filter((t) => t.model === m))]));
const bBy = Object.fromEntries(MODELS.flatMap((m) => ['letta', 'lme'].flatMap((s) => ['B1', 'B2'].map((r) => [`${m}/${s}/${r}`, bStats(trials.filter((t) => t.model === m && t.set === s && t.run === r))]))));
await fs.writeFile(path.join(RUN, 'results.md'), md);
await fs.writeFile(path.join(RUN, 'results.json'), JSON.stringify({ summary, usage: usageBy, variant_b: bBy, variant_c: cBy, set_apart: SET_APART, b_before_the_rule: oldB.map((t) => ({ trial: trialKey(t), refused_calls: refusedCalls(t), verdicts: Object.fromEntries(JUDGES.map(([v, j]) => [j, t[v]?.verdict ?? null])) })), pilot: [...pilot, ...probe].map((t) => ({ trial: trialKey(t), chats: chatKinds(t).map((w) => `${w.kind}: ${chatClass(w)}`), refused_calls: refusedCalls(t), verdicts: Object.fromEntries(JUDGES.map(([v, j]) => [j, t[v]?.verdict ?? null])) })), disagreements, judge_splits: judgeSplits, memory_judge_splits: memSplits, missing, ungraded, trials: perTrial }, null, 2));
console.log(md.slice(0, 6000));
