import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { registeredAgentPid } from './workerRegistry.mjs';

function dataDirWith(entries) {
  const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'attn-registry-'));
  entries.forEach((entry, index) => {
    const registryDir = path.join(dataDir, 'pty-hosts', `instance-${index}`, 'registry');
    fs.mkdirSync(registryDir, { recursive: true });
    fs.writeFileSync(path.join(registryDir, 'session.json'), JSON.stringify(entry));
  });
  return dataDir;
}

describe('registeredAgentPid', () => {

  it('refuses a recycled pid: alive, but running somewhere else', () => {
    const dataDir = dataDirWith([{ session_id: 'alpha', child_pid: process.pid }]);
    assert.equal(registeredAgentPid(dataDir, 'alpha', path.join(process.cwd(), 'nowhere')), null);
  });

  it('skips entries for other sessions and other daemon instances', () => {
    const dataDir = dataDirWith([
      { session_id: 'beta', child_pid: process.pid },
      { session_id: 'alpha', child_pid: process.pid },
    ]);
    assert.equal(registeredAgentPid(dataDir, 'alpha', process.cwd()), process.pid);
    assert.equal(registeredAgentPid(dataDir, 'gamma', process.cwd()), null);
  });
});
