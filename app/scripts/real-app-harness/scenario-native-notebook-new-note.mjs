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
  scenarioId: 'NATIVE-NOTEBOOK-NEW-NOTE', tier: 'tier2-local-mock-agent', prefix: 'native-notebook-new-note',
  metadata: { focus: "New agent's Note kind writes a note in writing-inbox and opens it beside the active agent; a comment on a typed sentence goes to that agent's terminal" },
});
const instance = currentHarnessInstance();
const cliPath = appCliInTree(options.appPath);
const cli = (...args) => execFileSync(cliPath, args, { encoding: 'utf8', env: { ...instanceCliEnv(instance), ATTN_WRAPPER_PATH: cliPath }, timeout: 30_000 });
const client = new UiAutomationClient({ appPath: options.appPath });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('quit_app', () => client.quitApp());
runner.registerFailureEvidence('native_screenshot', () => driver.screenshot(path.join(runner.runDir, 'failure-native.png')));
runner.registerFailureEvidence('native_tree', async () => runner.writeJson('failure-tree.json', await driver.tree()));

const NEW_AGENT = process.platform === 'darwin' ? 'mod+n' : 'ctrl+shift+n';
const SENTENCE = 'We ship the new launcher next week.';
const COMMENT = 'Say which day we ship.';
const REPLY = 'got the comment on the note';

function keysIn(tree) {
  const keys = [];
  const walk = (node) => {
    if (!node) return;
    if (node.key) keys.push(node.key);
    for (const child of node.children ?? []) walk(child);
  };
  walk(tree);
  return keys;
}

let shot = 0;
const frame = (name) => driver.screenshot(path.join(runner.runDir, `native-notebook-new-note-${String(++shot).padStart(2, '0')}-${name}.png`));

try {
  await runner.step('launch_app', () => launchFreshAppAndConnect(client, observer));
  await runner.step('widen_the_window_for_two_tiles', () => driver.setWindowBounds({ x: 0, y: 0, width: 1600, height: 1000 }));

  let desktop;
  await runner.step('make_a_desktop', async () => {
    const before = observer.currentDesktopId();
    desktop = await observer.createDesktop();
    runner.registerCleanup('close_desktop', () => observer.closeDesktop(desktop.id));
    if (before) runner.registerCleanup('restore_current_desktop', () => observer.returnToDesktop(before));
    await driver.click({ key: `sidebar.desktop.${desktop.id}` });
    await driver.waitFor({ key: 'launcher.path.field' });
  });

  const id = crypto.randomUUID();
  const cwd = path.join(runner.sessionDir, 'writer');
  let agent;
  await runner.step('an_agent_on_the_desktop', async () => {
    writeMockAgentFixture(cwd, { turns: [{ includes: 'warm-up', actions: [{ type: 'reply', text: 'the conversation is live' }] }], defaultActions: [{ type: 'reply', text: REPLY }] });
    const spawned = observer.waitForMessage((message) => message.event === 'spawn_result' && message.id === id && message, 'agent spawned', 60_000);
    observer.send({ cmd: 'spawn_session', id, agent: 'codex', cwd, profile_id: observer.profileId, placement: { desktop_id: desktop.id }, label: 'writer', cols: 100, rows: 30 });
    const result = await spawned;
    runner.assert(result.success && result.pane_id, 'spawn_session starts the agent', result);
    runner.registerCleanup('unregister_agent', () => observer.unregisterSession(id));
    agent = { pane: result.pane_id, runtimeId: (await observer.waitForTerminalPane(id)).runtime_id };
    await driver.state(`terminal:${agent.runtimeId}`, { includes: 'OpenAI Codex', timeoutMs: 60_000 });
    await driver.click({ key: `terminal.${agent.runtimeId}` });
    await driver.typeInto(null, 'warm-up');
    await driver.pressKey('Enter');
    await driver.state(`terminal:${agent.runtimeId}`, { includes: 'the conversation is live', timeoutMs: 30_000 });
    await frame('agent');
  });

  const token = crypto.randomBytes(4).toString('hex');
  const title = `Launch post ${token}`;
  const root = cli('settings', 'get', 'notebook.root.effective').trim();
  let file;
  await runner.step('new_agent_writes_a_note', async () => {
    await driver.pressKey(NEW_AGENT);
    await driver.waitFor({ key: 'new-session.path.field' });
    await driver.pressKey('alt+n');
    const folder = await driver.waitFor({ key: 'new-session.note-folder' });
    runner.assert(folder.name === 'writing-inbox/', 'a new note goes to writing-inbox', folder);
    await driver.typeInto({ key: 'new-session.path.field' }, title);
    await frame('launcher');
    await driver.pressKey('enter');
    await driver.waitFor({ key: 'new-session' }, { gone: true });
    const dir = path.join(root, 'writing-inbox');
    await observer.waitFor(() => fs.existsSync(dir) && fs.readdirSync(dir).some((name) => name.includes(token)), 'the note is written', 10_000);
    file = path.join(dir, fs.readdirSync(dir).find((name) => name.includes(token)));
    runner.registerCleanup('remove_the_note', () => fs.rmSync(file, { force: true }));
    runner.assert(fs.readFileSync(file, 'utf8') === `# ${title}\n\n`, 'the note starts with its title', fs.readFileSync(file, 'utf8'));
  });

  let tile;
  await runner.step('the_note_opens_beside_the_agent_bound_to_it', async () => {
    await observer.waitFor(async () => {
      const chip = keysIn(await driver.tree()).find((key) => /^notebook\.tile\..+\.agent$/.test(key));
      tile = chip?.slice('notebook.tile.'.length, -'.agent'.length);
      return Boolean(tile);
    }, 'an editor tile shows', 20_000);
    runner.registerCleanup('leave_no_tile_behind', () => observer.profileCommand('desktop_remove_leaf', { desktop_id: desktop.id, leaf_id: tile }));
    const chip = await driver.waitFor({ key: `notebook.tile.${tile}.agent` });
    runner.assert(chip.name === 'Agent: writer', 'the note names the agent it opened beside', chip);
    await driver.waitFor({ key: `terminal.${agent.runtimeId}` });
  });

  await runner.step('the_user_types_a_sentence', async () => {
    await driver.typeInto(null, SENTENCE);
    await observer.waitFor(() => fs.readFileSync(file, 'utf8').includes(SENTENCE), 'the sentence reaches the file', 10_000);
    runner.assert(fs.readFileSync(file, 'utf8').startsWith(`# ${title}\n${SENTENCE}`), 'the caret waited under the title', fs.readFileSync(file, 'utf8'));
    await frame('typed');
  });

  await runner.step('a_comment_on_the_sentence_goes_to_the_agent', async () => {
    await driver.pressKey('shift+home');
    const chipKey = keysIn(await driver.tree()).find((key) => key.startsWith(`notebook.tile.${tile}.`) && key.endsWith('.comment-chip'));
    runner.assert(chipKey, 'the selection offers Comment');
    await driver.click({ key: chipKey });
    await driver.typeInto({ key: `notebook.tile.${tile}.comment.field` }, COMMENT);
    await frame('comment');
    await driver.pressKey('enter');
    await driver.waitFor({ key: `notebook.tile.${tile}.agent.sent` });
    await driver.state(`terminal:${agent.runtimeId}`, { includes: COMMENT, timeoutMs: 30_000 });
    await driver.state(`terminal:${agent.runtimeId}`, { includes: REPLY, timeoutMs: 30_000 });
    await frame('arrived');
    await driver.screenshot(path.join(runner.runDir, 'native-notebook-new-note.png'));
  });

  await runner.finishSuccess({ desktopId: desktop.id, sessionId: id, tile, file });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
