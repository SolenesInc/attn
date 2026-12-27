#!/usr/bin/env node

import { readFileSync } from 'node:fs';
import { scenarioSkipReason } from './matrixDigest.mjs';
import { scenarioCatalog } from './scenarioCatalog.mjs';

const changedFiles = new Set(readFileSync(0, 'utf8').split('\n'));

const runnable = [];
for (const scenario of scenarioCatalog) {
  if (!changedFiles.has(`app/${scenario.command[1]}`)) {
    continue;
  }
  const skipReason = scenarioSkipReason(scenario, 'linux', {});
  if (skipReason) {
    console.error(`land: scenario ${scenario.id} changed and does not run on Linux: ${skipReason}`);
  } else {
    runnable.push(scenario.id);
  }
}
console.log(runnable.join(','));
