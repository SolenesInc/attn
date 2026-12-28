#!/usr/bin/env node

import fs from 'node:fs';
import path from 'node:path';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const HARNESS = 'claude';
const LAUNCHED = 'new_session_agent';
const OTHER = 'codex';
const FILTER = 'settings.route-picker.filter';
const STEER = 'Only the last token.';

function nodes(node) {
  return [node, ...(node.children ?? []).flatMap(nodes)];
}

function said(tree, key) {
  const top = nodes(tree).find((node) => node.key === key);
  return (top ? nodes(top) : []).flatMap((node) => [node.name, node.value]).filter(Boolean).join(' ');
}

function pickerRows(tree, list) {
  const top = nodes(tree).find((node) => node.key === `settings.route-picker.${list}`);
  return (top ? nodes(top) : []).filter((node) => node.role === 'list-box-option')
    .map((node) => ({ name: node.name, selected: node.states?.includes('selected') ?? false }));
}

function focusedKey(tree) {
  return nodes(tree).find((node) => node.states?.includes('focused'))?.key;
}

async function waitForChip(driver, key, suffix, timeoutMs = 10_000) {
  await driver.waitFor({ key });
  const deadline = Date.now() + timeoutMs;
  let last = '';
  while (Date.now() < deadline) {
    last = nodes(await driver.tree()).find((node) => node.key === key)?.value ?? '';
    if (last.endsWith(suffix)) return last;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`Timed out waiting for ${key} to end with ${JSON.stringify(suffix)}; got ${JSON.stringify(last)}`);
}

const options = parseCommonArgs(process.argv.slice(2));
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-ACP-CHAT', tier: 'tier2-local-mock-agent', prefix: 'native-acp-chat',
  metadata: { focus: 'A chat started from the launcher\'s Chat side opens on Claude Code, the new chat default, and leaves the launcher\'s last harness alone; it is talked to from its tile, all by keyboard: the model chord opens on the model the agent\'s "Default (recommended)" runs, with no row named Default, and picks the model and effort before the first turn, which runs on them; a model of another chat harness switches the chat to it behind a dim row, and back; words sent while it works steer it, Escape stops the run, and the continue chord runs it again' },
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
    for (const key of ['chat_agents_enabled', LAUNCHED]) queueDaemonSettingRestore(observer, key);
    observer.send({ cmd: 'set_setting', key: 'chat_agents_enabled', value: 'true' });
    observer.send({ cmd: 'set_setting', key: LAUNCHED, value: HARNESS });
    await observer.waitFor(() => observer.getSetting('chat_agents_enabled') === 'true' && observer.getSetting(LAUNCHED) === HARNESS, 'chat harnesses offered and the launcher on Claude Code');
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
  let id;
  let pane;
  await runner.step('the_launchers_chat_side_starts_a_chat_on_the_new_chat_default', async () => {
    const launched = observer.getSetting(LAUNCHED);
    await driver.click({ key: 'launcher.runs.chat' });
    await driver.typeInto({ key: 'launcher.path.field' }, cwd);
    await driver.screenshot(path.join(runner.runDir, 'native-acp-chat-launcher.png'));
    await driver.pressKey('Enter');
    const session = await observer.waitForSession({ directory: cwd });
    id = session.id;
    runner.registerCleanup('unregister_chat', () => observer.unregisterSession(id));
    runner.assert(session.agent === HARNESS && session.kind === 'chat', 'the chat opens on the new chat default, Claude Code, in a chat session', session);
    const log = await driver.waitFor({ role: 'log', name: 'Chat' });
    pane = (part) => `${log.key}.${part}`;
    await driver.waitFor({ key: pane('composer') });
    await observer.waitFor(() => observer.getSession(id)?.state === 'idle', 'the chat is idle');
    await driver.waitFor({ key: pane('status') }, { gone: true });
    await waitForChip(driver, `settings.route.chat.${id}`, 'Opus 5.5');
    runner.assert(launched === HARNESS && observer.getSetting(LAUNCHED) === HARNESS, 'a chat leaves the launcher\'s last harness alone', { before: launched, after: observer.getSetting(LAUNCHED) });
    await driver.click({ key: pane('composer') });
  });

  await runner.step('the_model_chord_picks_a_model_and_effort_before_the_first_turn', async () => {
    await driver.pressKey('mod+shift+m');
    await driver.waitFor({ key: FILTER });
    runner.assert(focusedKey(await driver.tree()) === FILTER, 'the picker opens with the keyboard in its filter', focusedKey(await driver.tree()));
    const models = pickerRows(await driver.tree(), 'models');
    runner.assert(
      JSON.stringify(models.map((row) => row.name).sort()) === JSON.stringify(['Haiku 5.5', 'Opus 5.5'])
        && JSON.stringify(models.filter((row) => row.selected).map((row) => row.name)) === JSON.stringify(['Opus 5.5']),
      'the picker lists no "Default (recommended)" row and selects the model it runs, Opus 5.5', models,
    );
    await driver.screenshot(path.join(runner.runDir, 'native-acp-chat-picker.png'));
    await driver.typeInto(null, 'haiku');
    await driver.pressKey('Enter');
    await waitForChip(driver, `settings.route.chat.${id}`, 'Haiku 5.5');
    await driver.waitFor({ key: FILTER }, { gone: true });
    await driver.pressKey('mod+shift+m');
    await driver.waitFor({ key: FILTER });
    await driver.pressKey('Right');
    const efforts = pickerRows(await driver.tree(), 'efforts');
    runner.assert(
      JSON.stringify(efforts.map((row) => row.name)) === JSON.stringify(['low', 'medium', 'high']) && !efforts.some((row) => row.selected),
      'the efforts list no "default" row, and none is selected, since the agent names no effort for its own', efforts,
    );
    await driver.pressKey('Down');
    await driver.pressKey('Down');
    await driver.pressKey('Enter');
    await waitForChip(driver, `settings.route.chat.${id}`, 'Haiku 5.5 · high');
    await driver.waitFor({ key: FILTER }, { gone: true });
  });

  await runner.step('the_first_turn_runs_on_the_picked_model', async () => {
    await type('model');
    await driver.pressKey('Enter');
    await driver.waitFor({ role: 'label', name: 'on claude-haiku-5-5 at high' });
    await driver.screenshot(path.join(runner.runDir, 'native-acp-chat-model.png'));
  });

  await runner.step('a_model_of_another_chat_harness_switches_the_chat_to_it_and_back', async () => {
    await driver.pressKey('mod+shift+m');
    await driver.waitFor({ key: FILTER });
    await driver.pressKey('Left');
    await driver.pressKey('Down');
    await driver.pressKey('Right');
    await driver.waitFor({ role: 'list-box-option', name: 'GPT-6.2 Astra' });
    await driver.typeInto(null, 'astra');
    await driver.pressKey('Enter');
    await driver.waitFor({ key: FILTER }, { gone: true });
    await observer.waitFor(() => observer.getSession(id)?.agent === OTHER, 'the chat runs on Codex');
    await type('model');
    await driver.pressKey('Enter');
    await driver.waitFor({ role: 'label', name: 'on gpt-6.2-astra at default' });
    const rowNames = nodes(await driver.tree()).map((node) => node.name ?? '');
    runner.assert(rowNames.some((name) => name.endsWith(' switched from Claude Code · claude-haiku-5-5 · high to Codex · gpt-6.2-astra')), 'a dim row marks the switch', rowNames.filter((name) => name.includes('switched')));
    runner.assert(rowNames.includes('on claude-haiku-5-5 at high'), 'the rows from before the switch stay', null);
    await driver.atRest();
    await driver.screenshot(path.join(runner.runDir, 'native-acp-chat-switched.png'));
    await driver.pressKey('mod+shift+m');
    await driver.waitFor({ key: FILTER });
    await driver.pressKey('Left');
    await driver.pressKey('Up');
    await driver.pressKey('Right');
    await driver.typeInto(null, 'haiku');
    await driver.pressKey('Enter');
    await driver.waitFor({ key: FILTER }, { gone: true });
    await observer.waitFor(() => observer.getSession(id)?.agent === HARNESS, 'the chat runs on Claude again');
    await observer.waitFor(() => observer.getSession(id)?.state === 'idle', 'the chat is idle again');
    await driver.waitFor({ key: pane('status') }, { gone: true });
  });

  await runner.step('words_sent_while_it_works_steer_it', async () => {
    await type('hold first');
    await driver.pressKey('Enter');
    await driver.waitFor({ role: 'label', name: 'holding first' });
    runner.assert(said(await driver.tree(), pane('status')).startsWith('Working'), 'the chat works on the words', said(await driver.tree(), pane('status')));
    await type(STEER);
    await driver.pressKey('Enter');
    await driver.waitFor({ key: pane('queue_tray') });
    const tray = said(await driver.tree(), pane('queue_tray'));
    runner.assert(tray.includes('Steering') && tray.includes(STEER), 'the words show in the tray as steering the run', tray);
  });

  await runner.step('escape_stops_the_run_and_the_continue_chord_runs_it_again', async () => {
    await driver.pressKey('Escape');
    await driver.waitFor({ key: pane('continue') });
    const composed = nodes(await driver.tree()).find((node) => node.key === pane('composer'))?.value;
    runner.assert(composed === STEER, 'the stop gives the waiting words back to the composer', composed);
    await driver.pressKey('mod+Enter');
    await driver.waitFor({ key: pane('continue') }, { gone: true });
    await observer.waitFor(() => observer.getSession(id)?.state === 'idle', 'the chat finishes after continue');
    await driver.waitFor({ key: pane('status') }, { gone: true });
    await driver.atRest();
  });

  const screenshot = path.join(runner.runDir, 'native-acp-chat.png');
  await runner.step('capture_window', () => driver.screenshot(screenshot));
  await runner.finishSuccess({ sessionId: id, screenshot });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
