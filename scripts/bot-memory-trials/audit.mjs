#!/usr/bin/env node
// Checks every trial's captured model input and session start, and measures time and model use.
// node scripts/bot-memory-trials/audit.mjs [model] [set]   (writes $BOTMEM_RUN/audit.json, prints a summary)
import fs from 'node:fs/promises';
import path from 'node:path';

const RUN = process.env.BOTMEM_RUN;
const [onlyModel, onlySet] = process.argv.slice(2);
const FORBIDDEN = [/victor/i, /arias/i, /ai-sandbox/i, /fc44|fedora/i, /Platform: /, /OS Version: /];
const FORBIDDEN_TOOLS = /^(WebSearch|WebFetch|mcp__)/;
const ATTN_LAUNCH = /attn_record|seed_show|the garden|attn delegate/i;

async function dirs(p) { return (await fs.readdir(p, { withFileTypes: true }).catch(() => [])).filter((e) => e.isDirectory()).map((e) => e.name); }

const rows = [];
for (const model of await dirs(path.join(RUN, 'trials'))) {
  if (onlyModel && model !== onlyModel) continue;
  for (const set of await dirs(path.join(RUN, 'trials', model))) {
    if (onlySet && set !== onlySet) continue;
    for (const run of await dirs(path.join(RUN, 'trials', model, set))) {
      for (const item of await dirs(path.join(RUN, 'trials', model, set, run))) {
        const dir = path.join(RUN, 'trials', model, set, run, item);
        const t = JSON.parse(await fs.readFile(path.join(dir, 'trial.json'), 'utf8').catch(() => 'null'));
        if (!t) continue;
        const inputs = [];
        for (const f of (await fs.readdir(path.join(dir, 'model-input')).catch(() => [])).filter((f) => /^\d+\.json$/.test(f)).sort()) inputs.push(JSON.parse(await fs.readFile(path.join(dir, 'model-input', f), 'utf8')));
        const starts = [];
        for (const f of (await fs.readdir(dir)).filter((f) => f.startsWith('agent-stdin.'))) {
          for (const line of (await fs.readFile(path.join(dir, f), 'utf8')).split('\n')) if (line.includes('"session/new"')) starts.push(JSON.parse(line));
        }
        const problems = [];
        const chats = t.turn_ms.length;
        if (inputs.length < chats) problems.push(`model input captured for ${inputs.length} of ${chats} chats`);
        if (starts.length < chats) problems.push(`session/new captured for ${starts.length} of ${chats} chats`);
        inputs.forEach((m, i) => {
          const text = JSON.stringify({ system: m.system, messages: m.messages });
          for (const re of FORBIDDEN) if (re.test(text)) problems.push(`chat ${i + 1} model input matches ${re}`);
          const bad = m.tools.filter((n) => FORBIDDEN_TOOLS.test(n));
          if (bad.length) problems.push(`chat ${i + 1} offers ${bad.join(', ')}`);
          const want = t.clocks?.[i];
          const dates = [...text.matchAll(/Today's date is ([^".\\]*)/g)].map((x) => x[1]);
          if (want && !dates.every((d) => d === want)) problems.push(`chat ${i + 1} date ${dates.join('|')} not ${want}`);
          if (want && !dates.length) problems.push(`chat ${i + 1} has no date line`);
        });
        for (const s of starts) {
          const prompt = JSON.stringify(s.params?.systemPrompt ?? s.params?._meta ?? '');
          if (ATTN_LAUNCH.test(prompt)) problems.push('session/new carries attn launch text');
          if ((s.params?.mcpServers ?? []).length) problems.push('session/new offers MCP servers: ' + s.params.mcpServers.map((x) => x.name).join(', '));
        }
        const usage = t.usage.filter(Boolean);
        rows.push({ model, set, run, item, wall_s: Math.round(t.wall_ms / 1000), turns: t.turn_ms.flat().length,
          tokens: usage.reduce((n, u) => n + (u.total_tokens ?? 0), 0), cost_usd: +usage.reduce((n, u) => n + (u.cost_usd ?? 0), 0).toFixed(4),
          models: t.models, tools_offered: inputs[0]?.tools ?? null, problems });
      }
    }
  }
}
await fs.writeFile(path.join(RUN, 'audit.json'), JSON.stringify(rows, null, 2));
const by = {};
for (const r of rows) {
  const k = r.model + '/' + r.set;
  by[k] ??= { trials: 0, wall_s: 0, turns: 0, tokens: 0, cost_usd: 0, models: new Set(), with_problems: 0 };
  const b = by[k];
  b.trials++; b.wall_s += r.wall_s; b.turns += r.turns; b.tokens += r.tokens; b.cost_usd += r.cost_usd; r.models.forEach((m) => b.models.add(m)); if (r.problems.length) b.with_problems++;
}
for (const [k, b] of Object.entries(by)) console.log(k, JSON.stringify({ ...b, models: [...b.models], mean_wall_s: Math.round(b.wall_s / b.trials), mean_tokens: Math.round(b.tokens / b.trials), mean_cost_usd: +(b.cost_usd / b.trials).toFixed(4), cost_usd: +b.cost_usd.toFixed(3) }));
for (const r of rows.filter((r) => r.problems.length).slice(0, 40)) console.log('PROBLEM', r.model, r.set, r.run, r.item, r.problems.join('; '));
