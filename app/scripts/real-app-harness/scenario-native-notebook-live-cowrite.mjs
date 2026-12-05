#!/usr/bin/env node

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { launchFreshAppAndConnect, parseCommonArgs } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import { writeMockAgentFixture } from './mockAgent.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const options = parseCommonArgs(process.argv.slice(2));
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-NOTEBOOK-LIVE-COWRITE', tier: 'tier2-local-mock-agent', prefix: 'native-notebook-live-cowrite',
  metadata: { agent: 'claude', focus: 'An agent writes the Notebook note open in the fullscreen Notebook with its file tool while the user types: no changed-on-disk notice, both changes reach the editor and the file, and undo takes back only the typing' },
});
const instance = currentHarnessInstance();
const cliPath = appCliInTree(options.appPath);
const cli = (...args) => execFileSync(cliPath, args, { encoding: 'utf8', env: { ...instanceCliEnv(instance), ATTN_WRAPPER_PATH: cliPath }, timeout: 30_000 });
const client = new UiAutomationClient({ appPath: options.appPath, launchEnv: { ATTN_WRAPPER_PATH: cliPath } });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('quit_app', () => client.quitApp());
runner.registerFailureEvidence('native_screenshot', () => driver.screenshot(path.join(runner.runDir, 'failure-native.png')));
runner.registerFailureEvidence('native_tree', async () => runner.writeJson('failure-tree.json', await driver.tree()));

const ORIGINAL = '# Cowrite probe\n\nThe original line.\n';
const AGENT = 'Written by the agent.';
const FIRST = 'Typed before the agent wrote.';
const SECOND = ' Typed while it wrote.';

function keysIn(tree) {
  const keys = new Set();
  const walk = (node) => {
    if (!node) return;
    if (node.key) keys.add(node.key);
    for (const child of node.children ?? []) walk(child);
  };
  walk(tree);
  return keys;
}

const read = (file) => fs.readFileSync(file, 'utf8');

try {
  await runner.step('launch_app', () => launchFreshAppAndConnect(client, observer));
  await runner.step('widen_the_window', () => driver.setWindowBounds({ x: 0, y: 0, width: 1600, height: 1000 }));

  const root = cli('settings', 'get', 'notebook.root.effective').trim();
  const basename = `cowrite-probe-${runner.runId}`;
  const file = path.join(root, `${basename}.md`);
  await runner.step('a_note_in_the_notebook', () => {
    fs.mkdirSync(root, { recursive: true });
    fs.writeFileSync(file, ORIGINAL, 'utf8');
    runner.registerCleanup('remove_the_note', () => fs.rmSync(file, { force: true }));
  });

  const id = crypto.randomUUID();
  await runner.step('an_agent_that_writes_the_note_with_its_file_tool', async () => {
    const cwd = path.join(runner.sessionDir, 'cowrite-agent');
    const writer = path.join(runner.runDir, 'agent-write.mjs');
    fs.writeFileSync(writer, [
      "import fs from 'node:fs';",
      'const [file, line] = process.argv.slice(2);',
      "const [heading, ...rest] = fs.readFileSync(file, 'utf8').split('\\n');",
      "fs.writeFileSync(file, [heading, '', line, ...rest].join('\\n'));",
    ].join('\n'), 'utf8');
    const used = JSON.stringify({ session_id: id, cwd, tool_name: 'Write', tool_input: { file_path: file, content: AGENT } });
    writeMockAgentFixture(cwd, {
      name: 'Cowriter',
      turns: [{ includes: 'write the note', actions: [
        { type: 'delay', ms: 400 },
        { type: 'exec', cmd: process.execPath, args: [writer, file, AGENT] },
        { type: 'attn', args: ['_hook-tool-use', id], input: used },
        { type: 'reply', text: 'Wrote the note.', state: 'idle' }] }],
    });
    const spawned = observer.waitForMessage((m) => m.event === 'spawn_result' && m.id === id && m, 'the agent spawned', 60_000);
    observer.send({ cmd: 'spawn_session', id, agent: 'claude', cwd, profile_id: observer.profileId, placement: {}, label: `cowriter-${runner.runId}`, cols: 100, rows: 30 });
    runner.assert((await spawned).success, 'spawn_session starts the agent');
    runner.registerCleanup('unregister_agent', () => observer.unregisterSession(id));
    await observer.waitFor(() => observer.terminalOf(id), 'the agent has a terminal', 30_000);
  });

  await runner.step('the_notebook_opens_the_note', async () => {
    await driver.run('notebook.openFullscreen');
    runner.registerCleanup('close_the_notebook', () => driver.pressKey('escape'));
    await driver.run('file.open');
    await driver.typeInto({ key: 'notebook.finder.field' }, basename);
    await driver.pressKey('enter');
    const title = await driver.waitFor({ key: 'notebook.document.title' });
    runner.assert(title.name === basename, 'the note opens', title);
  });

  await runner.step('the_user_types_while_the_agent_writes', async () => {
    await driver.click({ key: 'notebook.editor' }, { allowMiss: true });
    await driver.pressKey('mod+end');
    await driver.typeInto({ key: 'notebook.editor' }, FIRST);
    await observer.waitFor(() => read(file).includes(FIRST), 'the typing reaches the file', 10_000);
    observer.send({ cmd: 'pty_input', id: observer.terminalOf(id), data: 'write the note\r', source: 'automation' });
    await driver.typeInto({ key: 'notebook.editor' }, SECOND);
    await driver.waitFor({ role: 'label', name: AGENT }, { timeoutMs: 20_000 });
  });

  await runner.step('both_changes_are_in_the_file_and_no_notice_shows', async () => {
    await observer.waitFor(() => {
      const now = read(file);
      return now.includes(AGENT) && now.includes(FIRST + SECOND);
    }, 'the file holds the agent line and all the typing', 20_000);
    const keys = keysIn(await driver.tree());
    runner.assert(!keys.has('notice.text'), 'no notice shows', [...keys].filter((k) => k.startsWith('notice')));
    runner.assert(!keys.has('notebook.document.conflict'), 'no changed-on-disk conflict shows');
    await driver.screenshot(path.join(runner.runDir, 'native-notebook-live-cowrite-both.png'));
  });

  await runner.step('undo_takes_back_only_the_typing', async () => {
    await driver.pressKey('mod+z');
    await observer.waitFor(() => !read(file).includes(SECOND), 'the undo reaches the file', 10_000);
    const now = read(file);
    runner.assert(now.includes(AGENT), 'the agent line stays', now);
    await driver.waitFor({ role: 'label', name: AGENT });
    await driver.screenshot(path.join(runner.runDir, 'native-notebook-live-cowrite-undone.png'));
  });

  await runner.finishSuccess({ sessionId: id, file });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
