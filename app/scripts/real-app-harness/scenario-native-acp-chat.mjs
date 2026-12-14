#!/usr/bin/env node

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const HARNESS = 'claude';
const FILTER = 'settings.route-picker.filter';
const STEER = 'Only the last token.';

function nodes(node) {
  return [node, ...(node.children ?? []).flatMap(nodes)];
}

function said(tree, key) {
  const top = nodes(tree).find((node) => node.key === key);
  return (top ? nodes(top) : []).flatMap((node) => [node.name, node.value]).filter(Boolean).join(' ');
}

function focusedKey(tree) {
  return nodes(tree).find((node) => node.states?.includes('focused'))?.key;
}

const options = parseCommonArgs(process.argv.slice(2));
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-ACP-CHAT', tier: 'tier2-local-mock-agent', prefix: 'native-acp-chat',
  metadata: { focus: 'A chat on Claude Code over ACP is talked to from its tile, all by keyboard: the model chord picks the model and effort before the first turn, which runs on them, words sent while it works steer it, Escape stops the run, and the continue chord runs it again' },
});
const client = new UiAutomationClient({ appPath: options.appPath });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('quit_app', () => client.quitApp());
runner.registerFailureEvidence('native_screenshot', () => driver.screenshot(path.join(runner.runDir, 'failure-native.png')));
runner.registerFailureEvidence('native_tree', async () => runner.writeJson('failure-tree.json', await driver.tree()));

async function type(text) {
  await driver.pressKey(text[0] === text[0].toUpperCase() ? `shift+${text[0]}` : text[0]);
  await driver.typeInto(null, text.slice(1));
}

try {
  await runner.step('launch_app', () => launchFreshAppAndConnect(client, observer));

  await runner.step('offer_chat_harnesses', async () => {
    for (const key of ['chat_agents_enabled', `chat_model_${HARNESS}`, `chat_effort_${HARNESS}`]) queueDaemonSettingRestore(observer, key);
    observer.send({ cmd: 'set_setting', key: 'chat_agents_enabled', value: 'true' });
    await observer.waitFor(() => observer.getSetting('chat_agents_enabled') === 'true', 'chat harnesses offered');
  });

  let desktop;
  await runner.step('go_to_an_empty_desktop', async () => {
    const before = observer.currentDesktopId();
    desktop = await observer.createDesktop();
    runner.registerCleanup('close_desktop', () => observer.closeDesktop(desktop.id));
    if (before) runner.registerCleanup('restore_current_desktop', () => observer.returnToDesktop(before));
    await driver.click({ key: `sidebar.desktop.${desktop.id}` });
    await driver.waitFor({ key: 'launcher.path.field' });
  });

  const cwd = path.join(runner.sessionDir, 'acp-chat');
  fs.mkdirSync(cwd, { recursive: true });
  execFileSync('git', ['init', '-q', cwd]);
  let id;
  await runner.step('a_chat_spawn_starts_a_claude_chat', async () => {
    id = crypto.randomUUID();
    const spawned = observer.waitForMessage((message) => message.event === 'spawn_result' && message.id === id && message, 'chat spawned');
    observer.send({ cmd: 'spawn_session', id, agent: HARNESS, kind: 'chat', cwd, profile_id: observer.profileId, placement: { desktop_id: desktop.id }, label: 'chat', cols: 80, rows: 24 });
    const result = await spawned;
    runner.assert(result.success && result.pane_id, 'spawn_session starts the chat', result);
    runner.registerCleanup('unregister_chat', () => observer.unregisterSession(id));
    const session = await observer.waitForSession({ directory: cwd });
    runner.assert(session.agent === HARNESS && session.kind === 'chat', 'the chat runs on its harness in a chat session', session);
    await driver.click({ key: `tile.${result.pane_id}.chat.composer` });
  });

  let pane;
  let log;
  await runner.step('the_model_chord_picks_a_model_and_effort_before_the_first_turn', async () => {
    log = await driver.waitFor({ role: 'log', name: 'Chat' });
    pane = (part) => `${log.key}.${part}`;
    await driver.waitFor({ key: pane('status'), name: 'Ready' });
    await driver.pressKey('mod+shift+m');
    await driver.waitFor({ key: FILTER });
    runner.assert(focusedKey(await driver.tree()) === FILTER, 'the picker opens with the keyboard in its filter', focusedKey(await driver.tree()));
    await driver.typeInto(null, 'haiku');
    await driver.pressKey('Enter');
    await driver.waitFor({ key: pane('model'), name: 'Haiku' });
    await driver.waitFor({ key: FILTER }, { gone: true });
    await driver.pressKey('mod+shift+m');
    await driver.waitFor({ key: FILTER });
    await driver.pressKey('Right');
    await driver.pressKey('Down');
    await driver.pressKey('Down');
    await driver.pressKey('Down');
    await driver.pressKey('Enter');
    await driver.waitFor({ key: pane('model'), name: 'Haiku · high' });
    await driver.waitFor({ key: FILTER }, { gone: true });
  });

  await runner.step('the_first_turn_runs_on_the_picked_model', async () => {
    await type('model');
    await driver.pressKey('Enter');
    await driver.waitFor({ role: 'label', name: 'on haiku at high' });
    await driver.screenshot(path.join(runner.runDir, 'native-acp-chat-model.png'));
  });

  await runner.step('words_sent_while_it_works_steer_it', async () => {
    await type('hold first');
    await driver.pressKey('Enter');
    await driver.waitFor({ role: 'label', name: 'holding first' });
    runner.assert(said(await driver.tree(), pane('status')).startsWith('Working'), 'the chat works on the words', said(await driver.tree(), pane('status')));
    await type(STEER);
    await driver.pressKey('Enter');
    await driver.waitFor({ key: pane('inbox'), name: '1 message queued' });
  });

  await runner.step('escape_stops_the_run_and_the_continue_chord_runs_it_again', async () => {
    await driver.pressKey('Escape');
    await driver.waitFor({ key: pane('continue') });
    const composed = nodes(await driver.tree()).find((node) => node.key === pane('composer'))?.value;
    runner.assert(composed === STEER, 'the stop gives the waiting words back to the composer', composed);
    await driver.pressKey('mod+Enter');
    await driver.waitFor({ key: pane('continue') }, { gone: true });
    await driver.waitFor({ key: pane('status'), name: 'Ready' });
    await driver.atRest();
  });

  const screenshot = path.join(runner.runDir, 'native-acp-chat.png');
  await runner.step('capture_window', () => driver.screenshot(screenshot));
  await runner.finishSuccess({ sessionId: id, screenshot });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
