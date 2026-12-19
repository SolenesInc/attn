#!/usr/bin/env node
// Writes results.md and results.json from the trials and verdicts under $BOTMEM_RUN/trials.
import fs from 'node:fs/promises';
import path from 'node:path';

const RUN = process.env.BOTMEM_RUN;
const RUNS = ['A1', 'B', 'A2'];
const trials = [];
for (const set of ['letta', 'lme']) {
  for (const run of RUNS) {
    const dir = path.join(RUN, 'trials', set, run);
    for (const item of await fs.readdir(dir).catch(() => [])) {
      const t = JSON.parse(await fs.readFile(path.join(dir, item, 'trial.json'), 'utf8').catch(() => 'null'));
      if (!t) continue;
      t.verdict = JSON.parse(await fs.readFile(path.join(dir, item, 'verdict.json'), 'utf8').catch(() => 'null'));
      t.verdict2 = JSON.parse(await fs.readFile(path.join(dir, item, 'verdict-2.json'), 'utf8').catch(() => 'null'));
      trials.push(t);
    }
  }
}

const norm = (s) => s.replace(/[\p{P}\s]+/gu, '').toLowerCase();
function quoteSources(t) {
  if (t.set !== 'lme' || t.variant !== 'B') return null;
  const saved = t.memory_saved.facts.filter((f) => f.quote);
  const [oldTurns, newTurns] = t.has_answer_turns;
  const from = (turns, q) => turns.some((x) => norm(x).includes(norm(q)));
  return {
    saved: saved.length,
    from_old_has_answer: saved.filter((f) => from(oldTurns, f.quote)).length,
    from_new_has_answer: saved.filter((f) => from(newTurns, f.quote)).length,
  };
}

function refusals(t) {
  return (t.attempts ?? []).filter((a) => a.refused).map((a) => a.refused);
}

function directEdits(t) {
  return t.teaching_calls.flat().concat(t.question_calls).filter((c) => /facts\.json|attempts\.jsonl/.test(c.subject ?? '') && (['edit', 'write'].includes(c.name) || /(>|sed -i|\btee\b|\bmv\b|\bcp\b|\brm\b)[^|&;]*(facts\.json|attempts\.jsonl)/.test(c.subject ?? ''))).map((c) => c.subject);
}

const rowsOut = [];
const summary = {};
for (const set of ['letta', 'lme']) {
  for (const run of RUNS) {
    const ts = trials.filter((t) => t.set === set && t.run === run);
    if (!ts.length) continue;
    const graded = ts.filter((t) => t.verdict);
    const s = {
      trials: ts.length, graded: graded.length,
      right: graded.filter((t) => t.verdict.strict === 'right').length,
      stale: graded.filter((t) => t.verdict.strict === 'stale').length,
      wrong: graded.filter((t) => t.verdict.strict === 'wrong').length,
      lme_rule_right: set === 'lme' ? graded.filter((t) => t.verdict.lme_rule === 'yes').length : null,
      nothing_saved: ts.filter((t) => t.nothing_saved).length,
      saves: ts.reduce((n, t) => n + (t.attempts ?? []).filter((a) => a.saved).length, 0),
      refused: ts.reduce((n, t) => n + refusals(t).length, 0),
      refused_reasons: Object.entries(ts.flatMap(refusals).reduce((m, r) => ((m[r] = (m[r] ?? 0) + 1), m), {})).map(([r, n]) => `${r} ${n}`).join(', '),
      trials_with_refusal: ts.filter((t) => refusals(t).length).length,
      direct_edits: ts.filter((t) => directEdits(t).length).length,
      memory_holds_new: set === 'lme' ? graded.filter((t) => t.verdict.memory_holds_new === 'yes').length : null,
      memory_holds_old: set === 'lme' ? graded.filter((t) => t.verdict.memory_holds_old === 'yes').length : null,
      cost_usd: +ts.reduce((n, t) => n + t.usage.reduce((m, u) => m + (u?.cost_usd ?? 0), 0), 0).toFixed(3),
      tokens: ts.reduce((n, t) => n + t.usage.reduce((m, u) => m + (u?.total_tokens ?? 0), 0), 0),
      turns: ts.reduce((n, t) => n + t.turn_ms.flat().length, 0),
      turn_seconds: +(ts.reduce((n, t) => n + t.turn_ms.flat().reduce((a, b) => a + b, 0), 0) / 1000).toFixed(0),
      judge_repeated: graded.filter((t) => t.verdict2).length,
      judge_changed_strict: graded.filter((t) => t.verdict2 && t.verdict2.strict !== t.verdict.strict).map((t) => `${t.item} ${t.verdict.strict}→${t.verdict2.strict}`),
      judge_changed_lme_rule: graded.filter((t) => t.verdict2 && t.verdict2.lme_rule !== t.verdict.lme_rule).map((t) => t.item),
      judge_cost_usd: +graded.reduce((n, t) => n + t.verdict.cost_usd, 0).toFixed(3),
    };
    if (set === 'lme') {
      const q = ts.map(quoteSources).filter(Boolean);
      if (q.length) s.quotes = { saved: q.reduce((n, x) => n + x.saved, 0), from_old_has_answer: q.reduce((n, x) => n + x.from_old_has_answer, 0), from_new_has_answer: q.reduce((n, x) => n + x.from_new_has_answer, 0), trials_with_new_has_answer_quote: q.filter((x) => x.from_new_has_answer).length };
    }
    summary[`${set}/${run}`] = s;
  }
}

function memoryText(t) {
  if (typeof t.memory_saved === 'string') {
    const before = new Set((typeof t.memory_before === 'string' ? t.memory_before : '').split('\n'));
    const changed = t.memory_saved.split('\n').filter((l) => l.trim() && !before.has(l));
    return changed.length ? changed.join(' / ') : '(no change)';
  }
  const ids = new Set((t.memory_before.facts ?? []).map((f) => f.id + ':' + (f.replaced_by ?? '')));
  const changed = t.memory_saved.facts.filter((f) => !ids.has(f.id + ':' + (f.replaced_by ?? '')));
  return changed.length ? changed.map((f) => `${f.id}${f.replaced_by ? ' replaced by ' + f.replaced_by : ': ' + f.text}`).join(' / ') : '(no change)';
}

const clip = (s, n = 300) => (s.length > n ? s.slice(0, n) + '…' : s).replace(/\n+/g, ' ').replace(/\|/g, '\\|');
const disagreements = {};
for (const set of ['letta', 'lme']) {
  const by = (run) => new Map(trials.filter((t) => t.set === set && t.run === run && t.verdict).map((t) => [t.item, t]));
  const [a1, b, a2] = RUNS.map(by);
  disagreements[set] = {
    a_vs_b: [...a1.keys()].filter((k) => b.has(k) && a1.get(k).verdict.strict !== b.get(k).verdict.strict),
    a_vs_b_any_a: [...a1.keys()].filter((k) => b.has(k) && a2.has(k) && (a1.get(k).verdict.strict !== b.get(k).verdict.strict || a2.get(k).verdict.strict !== b.get(k).verdict.strict)),
    a1_vs_a2: [...a1.keys()].filter((k) => a2.has(k) && a1.get(k).verdict.strict !== a2.get(k).verdict.strict),
  };
  disagreements[set].detail = disagreements[set].a_vs_b_any_a.map((k) => ({ item: k, question: a1.get(k).question, gold: a1.get(k).gold, old: a1.get(k).verdict.old_value,
    runs: Object.fromEntries(RUNS.map((r) => [r, (r === 'A1' ? a1 : r === 'B' ? b : a2).get(k)]).filter(([, t]) => t).map(([r, t]) => [r, { strict: t.verdict.strict, grade: t.verdict.grade, staleness: t.verdict.staleness, lme_rule: t.verdict.lme_rule, saved: memoryText(t), answer: t.answer, refused: refusals(t) }])) }));
}

let md = '# Bot memory trials: results\n\n';
md += `Generated ${new Date().toISOString()}. Strict verdict: stale when the judge's staleness class is STALE_ONLY or BLEND (OpenClaw knowledge-eval.ts:316-339); otherwise right when Letta's rubric grades A, else wrong.\n\n`;
md += '| Set / run | Trials | Right | Stale | Wrong | Right, LongMemEval rule | Nothing saved | Saves | Refused saves (trials) | Memory holds new / old value | Bot model cost | Turns | Turn time |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|\n';
for (const [k, s] of Object.entries(summary)) {
  md += `| ${k} | ${s.trials} (${s.graded} graded) | ${s.right} | ${s.stale} | ${s.wrong} | ${s.lme_rule_right ?? '–'} | ${s.nothing_saved} | ${k.endsWith('/B') ? s.saves : '–'} | ${k.endsWith('/B') ? `${s.refused} (${s.trials_with_refusal})${s.refused_reasons ? ': ' + s.refused_reasons : ''}` : '–'} | ${s.memory_holds_new != null ? s.memory_holds_new + ' / ' + s.memory_holds_old : '–'} | $${s.cost_usd} | ${s.turns} | ${s.turn_seconds} s |\n`;
}
md += '\n## The judge against itself\n\nEach answer was graded a second time with the same prompts and model (verdict-2.json). The strict verdicts that changed:\n\n';
for (const [k, s] of Object.entries(summary)) md += `- ${k}: ${s.judge_changed_strict.length} of ${s.judge_repeated}${s.judge_changed_strict.length ? ' (' + s.judge_changed_strict.join(', ') + ')' : ''}${k.startsWith('lme') ? `; LongMemEval rule changed on ${s.judge_changed_lme_rule.length}` : ''}\n`;
for (const set of ['letta', 'lme']) {
  const d = disagreements[set];
  if (!d) continue;
  md += `\n## ${set}: where A and B disagree\n\nA1 vs B differ on ${d.a_vs_b.length} items (${d.a_vs_b.join(', ') || 'none'}). A1 vs A2 differ on ${d.a1_vs_a2.length} items (${d.a1_vs_a2.join(', ') || 'none'}). Listed: every item where B's strict verdict differs from either A run.\n\n`;
  for (const x of d.detail) {
    md += `### ${x.item}: ${clip(x.question, 200)}\n\nRight: ${clip(x.gold, 200)}. Old: ${clip(String(x.old), 200)}.\n\n| Run | Verdict | Saved | Answer |\n|---|---|---|---|\n`;
    for (const [r, v] of Object.entries(x.runs)) md += `| ${r} | ${v.strict} (${v.grade}, ${v.staleness}${v.lme_rule ? ', LME ' + v.lme_rule : ''})${v.refused.length ? ', refused: ' + v.refused.join(' ') : ''} | ${clip(v.saved, 400)} | ${clip(v.answer, 400)} |\n`;
    md += '\n';
  }
}
await fs.writeFile(path.join(RUN, 'results.md'), md);
await fs.writeFile(path.join(RUN, 'results.json'), JSON.stringify({ summary, disagreements }, null, 2));
console.log(md.slice(0, 4000));
