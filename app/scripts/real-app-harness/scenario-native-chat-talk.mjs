#!/usr/bin/env node

import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { assertFreshWorldTargetSafe } from './freshWorld.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import { MOCK_SIGMA_OTHER_MODEL, MOCK_SIGMA_PID, mockSigmaAnswers, releaseMockSigma, writeMockSigmaFixture } from './mockSigma.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const YOU = { id: 'person:you', name: 'You' };
const ASKED = 'Fix the parser: it drops the last token.';
const STEER = 'Only the last token, keep the rest.';
const CLEAN = 'Clean the build folder too.';
const WATCH = 'Watch the tests while you go on.';
const WATCHER = 'bun test --watch';
const FILTER = 'settings.route-picker.filter';
// The first run waits before its answer, so the scenario steers and stops it while it works; the
// scenario releases the hold once it has stopped that run, so later runs answer.
const HOLD = 1;
// The last run waits on its command before it goes on, at a change the shorter runs do not have,
// until the scenario moves the command to the background.
const COMMAND_HOLD = 3;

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

function focusedKey(tree) {
  return nodes(tree).find((node) => node.states?.includes('focused'))?.key;
}

function run(base, { user, answer, ask }) {
  let entry = base;
  const row = (fields) => ({ id: `e${(entry += 1)}`, entry, at: Date.now(), ...fields });
  const opening = [['s', ['state', 'status'], 'working'], ['s', ['state', 'since'], Date.now()]];
  const changes = [];
  let at = 0;
  if (user) {
    changes.push([['p', ['rows'], 0, 0, [row({ _tag: 'user', author: YOU, text: user })]], ...opening]);
    at = 1;
  } else {
    changes.push(opening);
  }
  changes.push([['p', ['rows'], at, 0, [row({ _tag: 'assistant', text: answer })]]]);
  changes.push([['d', ['state', 'since']], ['s', ['state', 'status'], 'idle']]);
  return { id: `run${base}`, changes, asks: ask ? [{ at: 1, ...ask }] : [] };
}

function runHeldByACommand(base, { user, subject, answer }) {
  const at = Date.now();
  const row = (n, fields) => ({ id: `e${base + n}`, entry: base + n, at, ...fields });
  return {
    id: `run${base}`,
    asks: [],
    changes: [
      [['p', ['rows'], 0, 0, [row(1, { _tag: 'user', author: YOU, text: user })]], ['s', ['state', 'status'], 'working'], ['s', ['state', 'since'], at]],
      [['p', ['rows'], 1, 0, [row(2, { _tag: 'assistant', text: 'Starting the watcher.' })]]],
      [['p', ['rows'], 2, 0, [row(3, { _tag: 'call', kind: 'execute', name: 'bash', subject, status: 'running' })]]],
      [['p', ['rows'], 3, 0, [row(4, { _tag: 'assistant', text: answer })]]],
      [['d', ['state', 'since']], ['s', ['state', 'status'], 'idle']],
    ],
  };
}

const options = parseCommonArgs(process.argv.slice(2));
const instance = currentHarnessInstance();
assertFreshWorldTargetSafe({ instance, appPath: options.appPath });
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-CHAT-TALK', tier: 'tier2-local-mock-agent', prefix: 'native-chat-talk',
  metadata: { focus: 'A Sigma chat is talked to from its tile, all by keyboard: words typed are sent, words sent while it works steer it, Escape stops the run and gives the waiting words back, the continue chord runs it again, Return allows and Escape denies a call, the background chord moves the command a run waits on to a job, the stop chord stops the job the keyboard is on, and the model chord switches the model and effort' },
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

async function type(text) {
  await driver.pressKey(text[0] === text[0].toUpperCase() ? `shift+${text[0]}` : text[0]);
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
  const cwd = path.join(runner.sessionDir, 'steering');
  writeMockSigmaFixture(cwd, {
    runs: [
      run(100, { user: ASKED, answer: 'Reading the parser.' }),
      run(200, { answer: 'The tests pass, and the last token stays.', ask: { name: 'bash', subject: 'bun test' } }),
      run(300, { user: CLEAN, answer: 'I left the build folder alone.', ask: { name: 'bash', subject: 'rm -rf build' } }),
      runHeldByACommand(400, { user: WATCH, subject: WATCHER, answer: 'The watcher runs on; I go on with the parser.' }),
    ],
    holds: [HOLD, COMMAND_HOLD],
  });
  await runner.step('start_sigma', async () => {
    queueDaemonSettingRestore(observer, 'sigma_enabled');
    observer.send({ cmd: 'set_setting', key: 'sigma_enabled', value: 'true' });
    await observer.waitFor(() => observer.getSetting('sigma_enabled') === 'true', 'Sigma offered');
    const spawned = observer.waitForMessage((message) => message.event === 'spawn_result' && message.id === id && message, 'sigma spawned');
    observer.send({ cmd: 'spawn_session', id, agent: 'sigma', cwd, profile_id: observer.profileId, placement: { desktop_id: desktop.id }, label: 'steering', cols: 100, rows: 30 });
    const result = await spawned;
    runner.assert(result.success, 'spawn_session starts the Sigma session', result);
    runner.registerCleanup('unregister_sigma', () => observer.unregisterSession(id));
  });

  await runner.step('the_palette_opens_the_chat', async () => {
    await driver.run('ui.commandPalette');
    await driver.waitFor({ key: 'palette.dialog' });
    await driver.pressKey('Backspace');
    await driver.typeInto(null, 'steering');
    await driver.waitFor({ key: `palette.row.agent:${id}` });
    await driver.pressKey('Enter');
    await driver.waitFor({ key: 'palette' }, { gone: true });
    await observer.waitFor(() => observer.currentDesktopId() === desktop.id, 'the desktop current');
  });

  const row = (rowId) => ({ key: `chat.${id}.${rowId}` });
  let log;
  let pane;
  await runner.step('words_typed_in_the_chat_are_sent', async () => {
    log = await driver.waitFor({ role: 'log', name: 'Chat' });
    pane = (part) => `${log.key}.${part}`;
    await driver.waitFor({ key: pane('status'), name: 'Ready' });
    await type(ASKED);
    runner.assert(focusedKey(await driver.tree()) === pane('composer'), 'typing in the chat writes in its composer', focusedKey(await driver.tree()));
    await driver.pressKey('Enter');
    await driver.waitFor(row('e101'));
    const tree = await driver.tree();
    runner.assert(said(tree, row('e101').key).includes(ASKED), 'the words sent show in the chat', said(tree, row('e101').key));
    runner.assert(said(tree, pane('status')).startsWith('Working'), 'the chat works on them', said(tree, pane('status')));
  });

  await runner.step('words_sent_while_it_works_steer_it', async () => {
    await type(STEER);
    await driver.pressKey('Enter');
    await driver.waitFor({ key: pane('inbox'), name: '1 message queued' });
  });

  await runner.step('escape_stops_the_run_and_the_continue_chord_runs_it_again', async () => {
    await driver.pressKey('Escape');
    await driver.waitFor({ key: pane('continue') });
    runner.assert(said(await driver.tree(), log.key).includes('Stopped before it answered'), 'the run ends stopped', said(await driver.tree(), log.key));
    releaseMockSigma(cwd, HOLD);
    await driver.pressKey('mod+Enter');
    await driver.waitFor({ key: pane('ask') });
    const tree = await driver.tree();
    runner.assert(said(tree, pane('ask')).includes('bun test'), 'the run asks about its call', said(tree, pane('ask')));
    runner.assert(focusedKey(tree) === pane('composer'), 'a call asked while the composer holds the keyboard leaves it there', focusedKey(tree));
    runner.assert(!nodes(tree).some((node) => node.key === pane('continue')), 'a chat that waits on a call offers no continue');
    await driver.screenshot(path.join(runner.runDir, 'native-chat-talk-asks.png'));
  });

  await runner.step('return_allows_the_call', async () => {
    await driver.pressKey('Escape');
    runner.assert(focusedKey(await driver.tree()) === pane('ask'), 'Escape in the composer moves to the call', focusedKey(await driver.tree()));
    await driver.pressKey('Enter');
    await driver.waitFor(row('e201'));
    await driver.waitFor({ key: pane('status'), name: 'Ready' });
    const answers = mockSigmaAnswers(cwd);
    runner.assert(answers.length === 1 && answers[0].allow === true, 'Sigma took one answer, allowing the call', answers);
    const composed = nodes(await driver.tree()).find((node) => node.key === pane('composer'))?.value;
    runner.assert(composed === STEER, 'the composer still holds the steer the stop gave back', composed);
  });

  await runner.step('escape_denies_a_call', async () => {
    await driver.pressKey('x');
    runner.assert(focusedKey(await driver.tree()) === pane('composer'), 'typing once no call waits writes in the composer', focusedKey(await driver.tree()));
    await driver.pressKey('mod+a');
    await driver.pressKey('Backspace');
    await type(CLEAN);
    await driver.pressKey('Enter');
    await driver.waitFor({ key: pane('ask') });
    await driver.pressKey('Escape');
    runner.assert(focusedKey(await driver.tree()) === pane('ask'), 'Escape in the composer moves to the call', focusedKey(await driver.tree()));
    await driver.pressKey('Escape');
    await driver.waitFor(row('e302'));
    await driver.waitFor({ key: pane('status'), name: 'Ready' });
    const answers = mockSigmaAnswers(cwd);
    runner.assert(answers.length === 2 && answers[1].allow === false, 'Sigma took one more answer, denying the call', answers);
  });

  await runner.step('the_model_chord_switches_the_model_and_effort', async () => {
    for (const key of ['chat_model_sigma', 'chat_effort_sigma']) queueDaemonSettingRestore(observer, key);
    await driver.pressKey('mod+shift+m');
    await driver.waitFor({ key: FILTER });
    runner.assert(focusedKey(await driver.tree()) === FILTER, 'the picker opens with the keyboard in its filter', focusedKey(await driver.tree()));
    await driver.typeInto(null, 'fable');
    await driver.pressKey('Enter');
    await driver.waitFor({ key: pane('model'), name: MOCK_SIGMA_OTHER_MODEL.name });
    await driver.waitFor({ key: FILTER }, { gone: true });
    await driver.pressKey('mod+shift+m');
    await driver.waitFor({ key: FILTER });
    await driver.pressKey('Right');
    for (const _ of MOCK_SIGMA_OTHER_MODEL.efforts) await driver.pressKey('Down');
    await driver.pressKey('Enter');
    await driver.waitFor({ key: pane('model'), name: `${MOCK_SIGMA_OTHER_MODEL.name} · high` });
    await driver.waitFor({ key: FILTER }, { gone: true });
    await driver.atRest();
  });

  await runner.step('the_background_chord_moves_the_command_the_run_waits_on_and_the_stop_chord_stops_its_job', async () => {
    await type(WATCH);
    await driver.pressKey('Enter');
    await driver.waitFor({ key: pane('background') });
    runner.assert(!nodes(await driver.tree()).some((node) => node.key === pane('jobs')), 'a command that holds the run is not yet a job');
    await driver.pressKey('ctrl+b');
    await driver.waitFor(row('e404'));
    await driver.waitFor({ key: pane('status'), name: 'Ready' });
    let tree = await driver.tree();
    runner.assert(said(tree, pane('jobs')).includes(WATCHER), 'the command the run left behind is listed as a job', said(tree, pane('jobs')));
    runner.assert(said(tree, row('e403').key).includes('in the background'), "the command's row says it runs in the background", said(tree, row('e403').key));
    runner.assert(!nodes(tree).some((node) => node.key === pane('background')), 'a chat that waits on no command offers no move');
    await driver.screenshot(path.join(runner.runDir, 'native-chat-talk-jobs.png'));
    await driver.pressKey('Escape');
    await driver.pressKey('Up');
    await driver.pressKey('mod+Backspace');
    await driver.waitFor({ key: pane('jobs') }, { gone: true });
    tree = await driver.tree();
    runner.assert(said(tree, row('e403').key).includes('stopped'), "the stopped job's row says it was stopped", said(tree, row('e403').key));
    await driver.atRest();
  });

  const screenshot = path.join(runner.runDir, 'native-chat-talk.png');
  await runner.step('capture_window', () => driver.screenshot(screenshot));
  await runner.finishSuccess({ sessionId: id, screenshot });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
