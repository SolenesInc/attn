import fs from 'node:fs';
import path from 'node:path';
import url from 'node:url';
import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  resolveScenarios,
  scenarioCatalog,
} from './scenarioCatalog.mjs';
import { planShards, readRecordedDurations } from './shardPlan.mjs';

describe('the Linux serial matrix', () => {
  it('has a recorded duration for each Linux scenario, so the App acceptance shards can be planned', () => {
    assert.doesNotThrow(() => planShards(resolveScenarios([]), readRecordedDurations(), 2, 'linux', {}));
  });
});

describe('every catalog command', () => {
  const harnessDir = path.dirname(url.fileURLToPath(import.meta.url));
  const appDir = path.resolve(harnessDir, '../..');

  it('runs a scenario file that exists', () => {
    const broken = scenarioCatalog
      .filter(({ command }) => command[0] !== 'node' || !/^scripts\/real-app-harness\/[\w.-]+\.mjs$/.test(command[1] ?? '') || !fs.existsSync(path.join(appDir, command[1])))
      .map(({ id, command }) => `${id}: ${command.join(' ')}`);

    assert.deepEqual(broken, []);
  });

  it('gives every skipOn entry a non-empty reason', () => {
    const missing = [];
    for (const scenario of scenarioCatalog) {
      if (!scenario.skipOn) continue;
      for (const [platform, reason] of Object.entries(scenario.skipOn)) {
        if (typeof reason !== 'string' || reason.trim() === '') {
          missing.push(`${scenario.id}.${platform}`);
        }
      }
    }
    assert.deepEqual(missing, []);
  });

});

describe('every scenario built on the scenario runner', () => {
  const harnessDir = path.dirname(url.fileURLToPath(import.meta.url));
  const runnerIds = new Set(scenarioCatalog.map((scenario) => scenario.runnerId).filter(Boolean));

  it('declares its tripwire in the catalog or on the runner', () => {
    const undeclared = [];
    for (const file of fs.readdirSync(harnessDir).filter((name) => name.startsWith('scenario-') && name.endsWith('.mjs'))) {
      const source = fs.readFileSync(path.join(harnessDir, file), 'utf8');
      if (!source.includes('createScenarioRunner(')) {
        continue;
      }
      const lines = source.split('\n');
      lines.forEach((line, index) => {
        const match = /scenarioId: '([^']+)'/.exec(line);
        if (!match || runnerIds.has(match[1])) {
          return;
        }
        if (!lines.slice(index, index + 12).some((option) => option.includes('allowRealAgents:'))) {
          undeclared.push(`${file}: ${match[1]}`);
        }
      });
    }

    assert.deepEqual(undeclared, [], 'add a scenarioCatalog entry or pass allowRealAgents to createScenarioRunner');
  });
});
