#!/usr/bin/env node

import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { writeMockModelCalls } from './agentTripwire.mjs';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const options = parseCommonArgs(process.argv.slice(2));
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-NOTEBOOK-REFINE', tier: 'tier2-local-mock-agent', prefix: 'native-notebook-refine',
  mockModelCalls: true,
  metadata: { agent: 'claude', focus: 'A selection refines through Mod+K: its card works beside the passage while typing goes on, Tab on the focused card accepts its alternative into the file, Esc drops another, and in a narrow editor tile the card sits under its passage' },
});
const cliPath = appCliInTree(options.appPath);
const cli = (...args) => execFileSync(cliPath, args, { encoding: 'utf8', env: { ...instanceCliEnv(currentHarnessInstance()), ATTN_WRAPPER_PATH: cliPath }, timeout: 30_000 });
const client = new UiAutomationClient({ appPath: options.appPath, launchEnv: { ATTN_WRAPPER_PATH: cliPath } });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('quit_app', () => client.quitApp());
runner.registerFailureEvidence('native_screenshot', () => driver.screenshot(path.join(runner.runDir, 'failure-native.png')));
runner.registerFailureEvidence('native_tree', async () => runner.writeJson('failure-tree.json', await driver.tree()));

const WORDY = 'We will probably ship it next week.';
const TIGHT = 'We ship next week.';
const UNCLEAR = 'The queue moves you on.';
const CLEAR = 'After each prompt, the queue takes you to the next agent.';
const TYPED = ' Typing goes on.';
const ORIGINAL = `# Plan\n\n${WORDY}\n\n${UNCLEAR}\n`;
const NEXT = process.platform === 'darwin' ? 'alt+n' : 'mod+alt+.';
const shot = (name) => driver.screenshot(path.join(runner.runDir, `native-notebook-refine-${name}.png`));
const read = (file) => fs.readFileSync(file, 'utf8');

function nodesWhere(node, test, found = []) {
  if (node && test(node)) found.push(node);
  for (const child of node?.children ?? []) nodesWhere(child, test, found);
  return found;
}

async function keysMatching(pattern) {
  return nodesWhere(await driver.tree(), (n) => pattern.test(n.key ?? '')).map((n) => n.key);
}

async function setSetting(key, value) {
  queueDaemonSettingRestore(observer, key);
  observer.send({ cmd: 'set_setting', key, value });
  await observer.waitFor(() => observer.getSetting(key) === value, `${key}=${value}`);
}

async function refineLine(editor, down, item) {
  await driver.click({ key: editor }, { allowMiss: true });
  await driver.pressKey('mod+up');
  for (let i = 0; i < down; i++) await driver.pressKey('down');
  await driver.pressKey('home');
  await driver.pressKey('shift+end');
  const before = new Set(await keysMatching(new RegExp(`^${editor.replaceAll('.', '\\.')}\\.suggestion\\.[^.]+$`)));
  await driver.pressKey('mod+k');
  await driver.waitFor({ key: `${editor}.refine.menu-menu` });
  await driver.click({ key: `${editor}.refine.${item}` });
  let card;
  await observer.waitFor(async () => {
    card = (await keysMatching(new RegExp(`^${editor.replaceAll('.', '\\.')}\\.suggestion\\.[^.]+$`))).find((k) => !before.has(k));
    return card;
  }, `a card for ${item}`, 20_000);
  return card;
}

try {
  await runner.step('launch_app', () => launchFreshAppAndConnect(client, observer));
  await runner.step('widen_the_window', () => driver.setWindowBounds({ x: 0, y: 0, width: 1600, height: 1000 }));

  const release = path.join(runner.runDir, 'release-tighten');
  let calls;
  await runner.step('the_model_answers_through_the_mock', async () => {
    await setSetting('model_calls.agent', 'claude');
    runner.registerCleanup('forget_the_model_calls', () => fs.rmSync(calls, { force: true }));
    calls = writeMockModelCalls([
      { includes: 'Tighten the passage', answer: JSON.stringify({ alternatives: [TIGHT, 'We ship it next week.'] }), release },
      { includes: 'Clarify the passage', answer: JSON.stringify({ alternatives: [CLEAR, 'The queue moves you to the next agent.'] }) },
    ]);
  });

  const basename = `refine-probe-${runner.runId}`;
  let file;
  await runner.step('a_note_in_the_notebook', () => {
    const root = cli('settings', 'get', 'notebook.root.effective').trim();
    file = path.join(root, `${basename}.md`);
    fs.mkdirSync(root, { recursive: true });
    fs.writeFileSync(file, ORIGINAL, 'utf8');
    runner.registerCleanup('remove_the_note', () => fs.rmSync(file, { force: true }));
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

  let tightened;
  await runner.step('mod_k_tighten_works_in_its_card_while_typing_goes_on', async () => {
    tightened = await refineLine('notebook.editor', 2, 'tighten');
    await driver.waitFor({ key: `${tightened}.working` });
    await driver.click({ key: 'notebook.editor' }, { allowMiss: true });
    await driver.pressKey('mod+down');
    await driver.pressKey('up');
    await driver.pressKey('end');
    await driver.typeInto(null, TYPED);
    await observer.waitFor(() => read(file).includes(`${UNCLEAR}${TYPED}`), 'the typing reaches the file', 10_000);
    runner.assert(await driver.find({ key: `${tightened}.working` }), 'the card still works after the typing');
    await shot('working');
  });

  await runner.step('the_card_offers_the_model_s_alternatives', async () => {
    fs.writeFileSync(release, '', 'utf8');
    const alternative = await driver.waitFor({ key: `${tightened}.alternative` }, { timeoutMs: 20_000 });
    runner.assert(alternative.name?.includes(TIGHT), 'the card shows the first alternative', alternative);
    await driver.waitFor({ key: `${tightened}.working` }, { gone: true });
    await driver.atRest();
    await shot('ready');
  });

  await runner.step('the_next_review_key_gives_the_card_the_keyboard_and_its_words_show_in_the_passage', async () => {
    await driver.pressKey(NEXT);
    await driver.atRest();
    await shot('word-diff');
  });

  await runner.step('tab_on_the_focused_card_accepts_it', async () => {
    await driver.pressKey('tab');
    await driver.waitFor({ key: tightened }, { gone: true });
    await observer.waitFor(() => read(file).includes(TIGHT) && !read(file).includes(WORDY), 'the accepted alternative reaches the file', 10_000);
    runner.assert(read(file).includes(`${UNCLEAR}${TYPED}`), 'the typing stays', read(file));
    await shot('accepted');
  });

  await runner.step('esc_on_the_focused_card_drops_it', async () => {
    const clarified = await refineLine('notebook.editor', 4, 'clarify');
    await driver.waitFor({ key: `${clarified}.alternative` }, { timeoutMs: 20_000 });
    await driver.click({ key: clarified });
    await driver.pressKey('escape');
    await driver.waitFor({ key: clarified }, { gone: true });
    runner.assert(await driver.find({ key: 'notebook.panel' }), 'Esc on the card drops it and leaves the notebook open');
    runner.assert(read(file).includes(`${UNCLEAR}${TYPED}`) && !read(file).includes(CLEAR), 'the passage stays as written', read(file));
    await driver.atRest();
    await shot('dropped');
    await driver.pressKey('escape');
    await driver.waitFor({ key: 'notebook.panel' }, { gone: true });
  });

  await runner.step('in_a_narrow_editor_tile_the_card_sits_under_its_passage', async () => {
    await driver.setWindowBounds({ x: 0, y: 0, width: 1000, height: 1000 });
    const before = observer.currentDesktopId();
    const desktop = await observer.createDesktop();
    runner.registerCleanup('close_desktop', () => observer.closeDesktop(desktop.id));
    if (before) runner.registerCleanup('restore_current_desktop', () => observer.returnToDesktop(before));
    await driver.click({ key: `sidebar.desktop.${desktop.id}` });
    await driver.waitFor({ key: 'launcher.path.field' });
    await driver.run('notebook.openTile');
    await driver.waitFor({ key: 'notebook.finder.field' });
    await driver.typeInto({ key: 'notebook.finder.field' }, basename);
    await driver.pressKey('enter');
    const [surface] = await keysMatching(/^notebook\.tile\.[^.]+\.surface$/);
    const tile = surface.replace(/\.surface$/, '');
    const card = await refineLine(`${tile}.editor`, 2, 'tighten');
    await driver.waitFor({ key: `${card}.alternative` }, { timeoutMs: 20_000 });
    const under = await keysMatching(new RegExp(`^${tile.replaceAll('.', '\\.')}\\.editor\\.line\\.[^.]+\\.text$`));
    runner.assert(under.length === 1, 'the passage row holds its card under it', under);
    await driver.atRest();
    await shot('narrow-tile');
    await driver.click({ key: card });
    await driver.pressKey('escape');
    await driver.waitFor({ key: card }, { gone: true });
    await driver.click({ key: surface }, { allowMiss: true });
    await driver.run('session.close');
    await driver.waitFor({ key: surface }, { gone: true });
  });

  await runner.finishSuccess({ file });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
