import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { readStoredSettings, storedSettingsChangedBetween } from './settingsIsolation.mjs';

function makeDb(dbPath, sql) {
  execFileSync('sqlite3', [dbPath, sql], { encoding: 'utf8' });
}

test('readStoredSettings reads split home.db and sibling machine.db without copied_from', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'attn-settings-isolation-'));
  try {
    const homeDb = path.join(dir, 'home.db');
    const machineDb = path.join(dir, 'machine.db');
    assert.deepEqual(readStoredSettings(homeDb), new Map());

    makeDb(homeDb, `
      CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
      INSERT INTO settings (key, value) VALUES ('theme', 'light'), ('empty_home', '');
    `);
    makeDb(machineDb, `
      CREATE TABLE machine_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
      INSERT INTO machine_settings (key, value) VALUES ('capture.shortcut', 'cmd+k'), ('empty_machine', '');
    `);

    const before = readStoredSettings(homeDb);
    assert.deepEqual(before, new Map([
      ['theme', 'light'],
      ['capture.shortcut', 'cmd+k'],
    ]));

    makeDb(machineDb, `UPDATE machine_settings SET value = 'cmd+j' WHERE key = 'capture.shortcut';`);
    const after = readStoredSettings(homeDb);
    assert.deepEqual(storedSettingsChangedBetween(before, after), [
      { key: 'capture.shortcut', was: 'cmd+k' },
    ]);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
