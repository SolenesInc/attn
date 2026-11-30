#!/usr/bin/env node

import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { assertFreshWorldTargetSafe } from './freshWorld.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import { MOCK_SIGMA_PID, recordedRuns, releaseMockSigma, writeMockSigmaFixture } from './mockSigma.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const fixtures = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../native/crates/attn-app/tests/fixtures/chat');
const QUICK = recordedRuns(path.join(fixtures, 'link-lab-runs.json')).find((run) => run.id === 'quick');
// The scroll spike's 301-run history (seed s-84dp0k), entries 12 to 9947, all before the run.
const HISTORY = JSON.parse(zlib.gunzipSync(fs.readFileSync(path.join(fixtures, 'sigma-history-2409.json.gz')))).rows;
// The recorded run sends its answer's first words in change 15 and the rest in 16, and folds
// its calls into one work row in change 18.
const PARTIAL = 16;
const FOLD = 18;
const ANSWER_LIVE = 'live.0';
const ANSWER = 'e10118.0';
const WORK = 'w10103.0';
const EDIT = 'toolu_013d5arqM3NRrMCyYBqWXMYi';
const TEST_RUN = 'toolu_01CQmgfHUSDwo6UYk8PC2uGu';

function nodes(node) {
  return [node, ...(node.children ?? []).flatMap(nodes)];
}

function within(tree, key) {
  const top = nodes(tree).find((node) => node.key === key);
  return top ? nodes(top) : [];
}

function said(tree, key) {
  return within(tree, key).flatMap((node) => [node.name, node.value]).filter(Boolean).join(' ');
}

const options = parseCommonArgs(process.argv.slice(2));
const instance = currentHarnessInstance();
assertFreshWorldTargetSafe({ instance, appPath: options.appPath });
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-CHAT-TILE', tier: 'tier2-local-mock-agent', prefix: 'native-chat-tile',
  metadata: { focus: 'A Sigma chat draws in its tile: an answer streams, a work row unfolds into its calls, a call opens its change and output, and Home and End reach the first and last of its rows, 2,409 of them older, all by keyboard' },
});
// Short, as Sigma's socket goes in it and a socket path holds at most 104 bytes on macOS.
const toolHome = fs.mkdtempSync(path.join(os.tmpdir(), 'attn-sigma-'));
process.env.ATTN_TOOL_HOME = toolHome;
const client = new UiAutomationClient({ appPath: options.appPath });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('quit_app', () => client.quitApp());
runner.registerCleanup('stop_mock_sigma', () => {
  const pidFile = path.join(toolHome, '.sigma', MOCK_SIGMA_PID);
  if (!fs.existsSync(pidFile)) return;
  try {
    process.kill(Number(fs.readFileSync(pidFile, 'utf8')), 'SIGTERM');
  } catch (error) {
    if (error.code !== 'ESRCH') throw error;
  }
  fs.rmSync(toolHome, { recursive: true, force: true });
});
runner.registerFailureEvidence('native_screenshot', () => driver.screenshot(path.join(runner.runDir, 'failure-native.png')));
runner.registerFailureEvidence('native_tree', async () => runner.writeJson('failure-tree.json', await driver.tree()));

try {
  await runner.step('launch_app_with_its_own_tool_home', async () => {
    await client.quitApp();
    execFileSync(appCliInTree(options.appPath), ['daemon', 'stop'], { env: instanceCliEnv(instance), encoding: 'utf8' });
    await launchFreshAppAndConnect(client, observer);
  });

  const startedOn = observer.currentDesktopId();
  if (startedOn) runner.registerCleanup('restore_current_desktop', () => observer.returnToDesktop(startedOn));
  let desktop;
  await runner.step('make_a_desktop', async () => {
    const taken = new Set(observer.desktops.map((d) => d.shortcut_slot).filter(Boolean));
    const slot = [1, 2, 3, 4, 5, 6, 7, 8, 9].find((n) => !taken.has(n));
    runner.assert(slot, 'a desktop slot is free for the scenario', observer.describeArrangement());
    const result = await observer.profileCommand('desktop_create', { profile_id: observer.profileId, shortcut_slot: slot });
    desktop = { id: result.desktops?.[0]?.id, slot };
    runner.assert(desktop.id, 'desktop_create makes a desktop', result);
    runner.registerCleanup('close_desktop', () => observer.closeDesktop(desktop.id));
    await observer.waitFor(() => observer.desktop(desktop.id), 'the desktop in the arrangement');
  });

  const id = crypto.randomUUID();
  const row = (rowId) => ({ key: `chat.${id}.${rowId}` });
  const cwd = path.join(runner.sessionDir, 'modules');
  writeMockSigmaFixture(cwd, { runs: [QUICK], holds: [PARTIAL, FOLD], history: HISTORY });
  await runner.step('start_sigma', async () => {
    queueDaemonSettingRestore(observer, 'sigma_enabled');
    observer.send({ cmd: 'set_setting', key: 'sigma_enabled', value: 'true' });
    await observer.waitFor(() => observer.getSetting('sigma_enabled') === 'true', 'Sigma offered');
    const spawned = observer.waitForMessage((message) => message.event === 'spawn_result' && message.id === id && message, 'sigma spawned');
    observer.send({ cmd: 'spawn_session', id, agent: 'sigma', cwd, profile_id: observer.profileId, placement: { desktop_id: desktop.id }, label: 'modules', cols: 100, rows: 30, initial_prompt: QUICK.changes[0][0][4][0].text });
    const result = await spawned;
    runner.assert(result.success, 'spawn_session starts the Sigma session', result);
    runner.registerCleanup('unregister_sigma', () => observer.unregisterSession(id));
  });

  await runner.step('the_palette_opens_the_chat', async () => {
    await driver.run('ui.commandPalette');
    await driver.waitFor({ key: 'palette.dialog' });
    await driver.pressKey('Backspace');
    await driver.typeInto(null, 'modules');
    await driver.waitFor({ key: `palette.row.agent:${id}` });
    await driver.pressKey('Enter');
    await driver.waitFor({ key: 'palette' }, { gone: true });
    await observer.waitFor(() => observer.currentDesktopId() === desktop.id, 'the desktop current');
  });

  let log;
  let strip;
  await runner.step('the_answer_streams_into_its_row', async () => {
    log = await driver.waitFor({ role: 'log', name: 'Chat' });
    strip = log.key.replace(/\.chat$/, '.chat.status');
    await driver.waitFor(row(ANSWER_LIVE));
    const tree = await driver.tree();
    runner.assert(said(tree, row(ANSWER_LIVE).key).includes('All'), 'the answer shows its first words while it streams', said(tree, row(ANSWER_LIVE).key));
    runner.assert(said(tree, strip).startsWith('Working for'), 'the strip says the run works', said(tree, strip));
    releaseMockSigma(cwd, PARTIAL);
    await driver.waitFor(row(ANSWER));
    const answered = said(await driver.tree(), row(ANSWER).key);
    runner.assert(answered.includes('9 tests across the three files pass'), 'the rest of the answer streams into the same row', answered);
    releaseMockSigma(cwd, FOLD);
    await driver.waitFor(row(WORK));
    await driver.waitFor({ key: strip, name: 'Ready' });
    const work = said(await driver.tree(), row(WORK).key);
    runner.assert(['read 3 files', '3 edits in 3 files', 'ran 1 command'].every((part) => work.includes(part)), 'the calls fold into one work row that says what they did', work);
  });

  await runner.step('keys_unfold_the_work_row_into_its_calls', async () => {
    await driver.pressKey('Up');
    let tree = await driver.tree();
    runner.assert(nodes(tree).find((node) => node.key === log.key)?.activeDescendant === row(ANSWER).key, 'the first step lands on the newest row', nodes(tree).find((node) => node.key === log.key));
    await driver.pressKey('Up');
    await driver.pressKey('Enter');
    await driver.waitFor(row(`${WORK}/${EDIT}`));
    tree = await driver.tree();
    runner.assert(within(tree, row(WORK).key)[0]?.states?.includes('expanded'), 'Enter opens the work row', within(tree, row(WORK).key)[0]);
  });

  await runner.step('a_call_opens_its_change_and_output', async () => {
    let tree = await driver.tree();
    const calls = nodes(tree).filter((node) => node.key?.startsWith(`${row(WORK).key}/`)).map((node) => node.key);
    const steps = calls.indexOf(row(`${WORK}/${EDIT}`).key) + 1;
    runner.assert(steps > 0, 'the edit is among the calls the work row stands for', calls);
    for (let i = 0; i < steps; i += 1) await driver.pressKey('Down');
    await driver.pressKey('Enter');
    tree = await driver.tree();
    const opened = said(tree, row(`${WORK}/${EDIT}`).key);
    runner.assert(opened.includes('+let i = 0;') && opened.includes('-let i = 1;'), 'the edit shows its change', opened);
    const further = calls.indexOf(row(`${WORK}/${TEST_RUN}`).key) - calls.indexOf(row(`${WORK}/${EDIT}`).key);
    runner.assert(further > 0, 'the test run follows the edit among the calls', calls);
    for (let i = 0; i < further; i += 1) await driver.pressKey('Down');
    await driver.pressKey('Enter');
    const ran = said(await driver.tree(), row(`${WORK}/${TEST_RUN}`).key);
    runner.assert(ran.includes('Ran 9 tests across 3 files'), 'the test run shows its output', ran);
  });

  await runner.step('home_and_end_reach_the_first_and_last_rows', async () => {
    await driver.pressKey('Home');
    const first = row(HISTORY[0].id);
    await driver.waitFor(first);
    let tree = await driver.tree();
    runner.assert(nodes(tree).find((node) => node.key === log.key)?.activeDescendant === first.key, 'Home goes to the first of the 2,409 older rows', nodes(tree).find((node) => node.key === log.key));
    await driver.pressKey('End');
    await driver.waitFor(row(ANSWER));
    tree = await driver.tree();
    runner.assert(nodes(tree).find((node) => node.key === log.key)?.activeDescendant === row(ANSWER).key, 'End comes back to the answer', nodes(tree).find((node) => node.key === log.key));
    await driver.atRest();
  });

  const screenshot = path.join(runner.runDir, 'native-chat-tile.png');
  await runner.step('capture_window', () => driver.screenshot(screenshot));
  await runner.finishSuccess({ sessionId: id, screenshot });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
