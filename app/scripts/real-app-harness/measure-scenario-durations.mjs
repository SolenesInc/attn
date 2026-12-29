#!/usr/bin/env node

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { scenarioSkipReason } from './matrixDigest.mjs';
import { resolveScenarios } from './scenarioCatalog.mjs';
import { durationsPath, readRecordedDurations } from './shardPlan.mjs';

const JOB = 'app-acceptance-shard';
const DEFAULT_RUNS = 50;

const REGENERATE = 'node app/scripts/real-app-harness/measure-scenario-durations.mjs';
const SERVICE = process.env.ATTN_TEST_HISTORY_URL || 'https://attn-test-history.int.caketroll.cloud';
const TOKEN = path.join(process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config'), 'attn-test-history', 'token');

const USAGE = `Usage: node scripts/real-app-harness/measure-scenario-durations.mjs [--runs <count>]

Rewrites scenario-durations.json from CI's receipts in the history service
(docs/internal/test-history.md): the median seconds of each scenario's passing
first attempt over the newest <count> CI runs of the ${JOB} job (default ${DEFAULT_RUNS}).`;

function parseArgs(argv) {
  let runs = DEFAULT_RUNS;
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--runs') {
      runs = Number(argv[i + 1]);
      i += 1;
    } else {
      throw new Error(`${USAGE}\n\nUnknown argument: ${argv[i]}`);
    }
  }
  if (!Number.isInteger(runs) || runs < 1) {
    throw new Error(`${USAGE}\n\n--runs takes a positive integer`);
  }
  return runs;
}

async function shardReceipts() {
  const headers = { Authorization: `Bearer ${fs.readFileSync(TOKEN, 'utf8').trim()}` };
  const receipts = [];
  for (let page = { next: 0, more: true }; page.more;) {
    const query = new URLSearchParams({ repo: 'github.com/SolenesInc/attn', artifact: `test-receipts-${JOB}`, after: page.next });
    const response = await fetch(`${SERVICE}/v1/receipts?${query}`, { headers });
    if (!response.ok) throw new Error(`${SERVICE} answered ${response.status}: ${await response.text()}`);
    page = await response.json();
    receipts.push(...page.receipts.map(({ receipt }) => receipt)
      .filter((receipt) => receipt.runner === 'native' && receipt.source?.kind === 'ci' && receipt.source.job === JOB));
  }
  return receipts;
}

function newestRuns(receipts, count) {
  const runs = new Map();
  for (const receipt of receipts) {
    const run = runs.get(receipt.source.run_id) ?? { id: receipt.source.run_id, startedAt: receipt.command.started_at, receipts: [] };
    if (receipt.command.started_at < run.startedAt) {
      run.startedAt = receipt.command.started_at;
    }
    run.receipts.push(receipt);
    runs.set(run.id, run);
  }
  return [...runs.values()].sort((a, b) => b.startedAt.localeCompare(a.startedAt)).slice(0, count);
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
}

function passingFirstAttempts(runs) {
  const samples = new Map();
  for (const run of runs) {
    for (const receipt of run.receipts) {
      for (const result of receipt.results ?? []) {
        if (result.attempt !== 1 || result.outcome !== 'pass' || !result.unit.startsWith('native ')) continue;
        const id = result.unit.slice('native '.length);
        samples.set(id, [...(samples.get(id) ?? []), result.elapsed_ms / 1000]);
      }
    }
  }
  return samples;
}

async function main() {
  const runCount = parseArgs(process.argv.slice(2));
  const runs = newestRuns(await shardReceipts(), runCount);
  if (runs.length < runCount) {
    throw new Error(`The history service holds ${runs.length} CI runs of ${JOB}, fewer than the ${runCount} asked for`);
  }
  const samples = passingFirstAttempts(runs);
  const catalog = resolveScenarios([]);
  const ids = catalog.filter((scenario) => !scenarioSkipReason(scenario, 'linux', {})).map((scenario) => scenario.id);
  const unmeasured = ids.filter((id) => !samples.has(id));
  if (unmeasured.length > 0) {
    throw new Error(`No passing first attempt of ${unmeasured.join(', ')} in the newest ${runCount} CI runs of ${JOB}`);
  }
  const handWeights = readRecordedDurations();
  const offLinux = catalog
    .filter((scenario) => scenarioSkipReason(scenario, 'linux', {}) && typeof handWeights[scenario.id] === 'number')
    .map((scenario) => scenario.id);

  const seconds = Object.fromEntries([
    ...ids.map((id) => [id, Math.round(median(samples.get(id)) * 10) / 10]),
    ...offLinux.map((id) => [id, handWeights[id]]),
  ].sort(([a], [b]) => a.localeCompare(b)));
  const durations = {
    receipt: {
      source: `median elapsed seconds of each scenario's passing first attempt in the test-history receipts of CI's ${JOB} job; scenarios CI's Linux shards skip keep their hand weight`,
      runs: runs.map((run) => `https://github.com/SolenesInc/attn/actions/runs/${run.id}`),
      from: runs.at(-1).startedAt,
      to: runs[0].startedAt,
      matrixSeconds: Math.round(Object.values(seconds).reduce((sum, value) => sum + value, 0) * 10) / 10,
      regenerate: REGENERATE,
    },
    seconds,
  };
  fs.writeFileSync(durationsPath, `${JSON.stringify(durations, null, 2)}\n`);
  console.log(`Wrote ${path.relative(process.cwd(), durationsPath)}: ${Object.keys(seconds).length} scenarios, `
    + `${durations.receipt.matrixSeconds}s of work over ${runs.length} runs from ${durations.receipt.from} to ${durations.receipt.to}`);
}

try {
  await main();
} catch (error) {
  console.error(error.message);
  process.exit(1);
}
