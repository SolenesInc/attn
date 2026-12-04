#!/usr/bin/env node

import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { assertFreshWorldTargetSafe } from './freshWorld.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import { MOCK_SIGMA_PID, MOCK_SIGMA_SIGN_IN_CODE, recordedRuns, writeMockSigmaAccounts, writeMockSigmaFixture } from './mockSigma.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const fixtures = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../native/crates/attn-app/tests/fixtures/chat');
const QUICK = recordedRuns(path.join(fixtures, 'link-lab-runs.json')).find((run) => run.id === 'quick');
const ANSWER = 'e10118.0';
const WAITING = 'carry on with the modules';

function nodes(node) {
  return [node, ...(node.children ?? []).flatMap(nodes)];
}

function focusedKey(tree) {
  return nodes(tree).find((node) => node.states?.includes('focused'))?.key;
}

const options = parseCommonArgs(process.argv.slice(2));
const instance = currentHarnessInstance();
assertFreshWorldTargetSafe({ instance, appPath: options.appPath });
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-CHAT-SIGN-IN', tier: 'tier2-local-mock-agent', prefix: 'native-chat-sign-in',
  metadata: { focus: 'A Sigma chat whose provider has no account signs in from its dock by keyboard alone: Return in the composer starts the sign-in, its shell takes the keys, the provider signs in there, the card goes and the composer takes the keys back, and Return sends the words that waited' },
});
// Short, as Sigma's socket goes in it and a socket path holds at most 104 bytes on macOS.
const toolHome = fs.mkdtempSync(path.join(os.tmpdir(), 'attn-sigma-'));
process.env.ATTN_TOOL_HOME = toolHome;
// The recorded run's conversation asks the provider `claude`.
writeMockSigmaAccounts(path.join(toolHome, '.sigma'), [{ id: QUICK.first.state.model.provider, name: 'Claude', status: 'signed_out', account: 'scenario@example.com' }]);
const client = new UiAutomationClient({ appPath: options.appPath });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
const shot = (name) => driver.screenshot(path.join(runner.runDir, `${name}.png`));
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

async function type(text) {
  await driver.pressKey(text[0]);
  await driver.typeInto(null, text.slice(1));
}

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
  const cwd = path.join(runner.sessionDir, 'modules');
  writeMockSigmaFixture(cwd, { runs: [QUICK] });
  await runner.step('start_sigma', async () => {
    queueDaemonSettingRestore(observer, 'sigma_enabled');
    observer.send({ cmd: 'set_setting', key: 'sigma_enabled', value: 'true' });
    await observer.waitFor(() => observer.getSetting('sigma_enabled') === 'true', 'Sigma offered');
    const spawned = observer.waitForMessage((message) => message.event === 'spawn_result' && message.id === id && message, 'sigma spawned');
    observer.send({ cmd: 'spawn_session', id, agent: 'sigma', cwd, profile_id: observer.profileId, placement: { desktop_id: desktop.id }, label: 'modules', cols: 100, rows: 30 });
    const result = await spawned;
    runner.assert(result.success, 'spawn_session starts the Sigma session', result);
    runner.registerCleanup('unregister_sigma', () => observer.unregisterSession(id));
  });

  let pane;
  await runner.step('the_palette_opens_the_chat', async () => {
    await driver.run('ui.commandPalette');
    await driver.waitFor({ key: 'palette.dialog' });
    await driver.pressKey('Backspace');
    await driver.typeInto(null, 'modules');
    await driver.waitFor({ key: `palette.row.agent:${id}` });
    await driver.pressKey('Enter');
    await driver.waitFor({ key: 'palette' }, { gone: true });
    await observer.waitFor(() => observer.currentDesktopId() === desktop.id, 'the desktop current');
    const log = await driver.waitFor({ role: 'log', name: 'Chat' });
    pane = (part) => `${log.key}.${part}`;
  });

  await runner.step('the_dock_asks_for_a_sign_in_and_the_words_wait', async () => {
    await driver.waitFor({ key: pane('sign_in') });
    runner.assert((await driver.find({ key: pane('sign_in.sign_in') }))?.name?.includes('Sign in'), 'the card offers Sign in', await driver.find({ key: pane('sign_in.sign_in') }));
    await type(WAITING);
    runner.assert(focusedKey(await driver.tree()) === pane('composer'), 'typing in the chat writes in its composer', focusedKey(await driver.tree()));
    await shot('01-signed-out');
  });

  let terminal;
  await runner.step('return_starts_the_sign_in_and_its_shell_takes_the_keys', async () => {
    const before = new Set(observer.terminalBindings.keys());
    await driver.pressKey('Enter');
    terminal = await observer.waitFor(() => [...observer.terminalBindings.keys()].find((t) => !before.has(t)), 'the sign-in shell', 30_000);
    await driver.state(`terminal:${terminal}`, { includes: 'login', timeoutMs: 30_000 });
    runner.assert(focusedKey(await driver.tree()) !== pane('composer'), 'the shell holds the keys, not the composer', focusedKey(await driver.tree()));
    runner.assert(!(await driver.find({ key: `chat.${id}.${ANSWER}` })), 'nothing was sent while the provider had no account');
    await shot('02-sign-in-shell');
  });

  await runner.step('the_provider_signs_in_in_the_shell', async () => {
    await driver.pressKey('Enter');
    await driver.state(`terminal:${terminal}`, { includes: 'Paste the code', timeoutMs: 30_000 });
    await driver.typeInto(null, MOCK_SIGMA_SIGN_IN_CODE);
    await driver.pressKey('Enter');
    await driver.waitFor({ key: pane('sign_in') }, { gone: true, timeoutMs: 30_000 });
    runner.assert(focusedKey(await driver.tree()) === pane('composer'), 'the composer takes the keys back once the provider signs in', focusedKey(await driver.tree()));
    const composed = nodes(await driver.tree()).find((node) => node.key === pane('composer'))?.value;
    runner.assert(composed === WAITING, 'the composer still holds the words that waited', composed);
    await shot('03-signed-in');
  });

  await runner.step('return_sends_the_words_that_waited', async () => {
    await driver.pressKey('Enter');
    await driver.waitFor({ key: `chat.${id}.${ANSWER}` }, { timeoutMs: 30_000 });
    const composed = nodes(await driver.tree()).find((node) => node.key === pane('composer'))?.value;
    runner.assert(!composed, 'the words left the composer as they were sent', composed);
    await driver.waitFor({ key: pane('status'), name: 'Ready' });
    await driver.atRest();
  });

  const screenshot = path.join(runner.runDir, 'native-chat-sign-in.png');
  await runner.step('capture_window', () => driver.screenshot(screenshot));
  await runner.finishSuccess({ sessionId: id, screenshot });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
