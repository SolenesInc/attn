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
  scenarioId: 'NATIVE-NOTEBOOK-REVIEW-MARKS', tier: 'tier2-local-mock-agent', prefix: 'native-notebook-review-marks',
  metadata: { agent: 'claude', focus: "An agent's edits to the open Notebook note arrive marked and counted; the next-review key reaches each edit's card, R reviews one, holding Alt tints the authors' text, Revert puts back the words another removed, the outline's dots clear with them, and nothing repaints while idle" },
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

const CUT = ' after the review';
const ADDED = 'Agents go first.';
const ORIGINAL = `# Review probe\n\n## Why\n\nWe ship on Friday${CUT}.\n\n## How\n\nOne step at a time.\n`;
const CARD = 'notebook.editor.review';
const NEXT = process.platform === 'darwin' ? 'alt+n' : 'mod+alt+.';
const COUNTER = 'notebook.editor.to-review';
const WAITS = 'Holds an edit to review';
/**
 * Receipt (attn-linux, Xvfb, 2026-12-05): with a marked edit shown and the caret in the note, quiet
 * 20 s windows took 0 ticks; bursts of 25 to 168 ticks came after agent turns with or without marks.
 * A repaint loop costs every window, so one quiet window in four proves there is none.
 */
const QUIET_TICKS = 2;
const IDLE_MS = 10_000;
const WINDOWS = 4;
const shot = (name) => driver.screenshot(path.join(runner.runDir, `native-notebook-review-marks-${name}.png`));
const read = (file) => fs.readFileSync(file, 'utf8');

function nodesWhere(node, test, found = []) {
  if (node && test(node)) found.push(node);
  for (const child of node?.children ?? []) nodesWhere(child, test, found);
  return found;
}

const find = (tree, key) => nodesWhere(tree, (n) => n.key === key)[0];

async function counter() {
  return find(await driver.tree(), COUNTER)?.name ?? null;
}

async function outlineWaits() {
  const tree = await driver.tree();
  return [0, 1, 2].map((i) => find(tree, `notebook.outline.${i}`)?.description === WAITS);
}

async function cardSays() {
  const card = find(await driver.tree(), CARD);
  return card ? nodesWhere(card, () => true).map((n) => n.name).filter(Boolean) : null;
}

function cpuTicks(pid) {
  if (process.platform === 'linux') {
    const fields = fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' ');
    return { ticks: Number(fields[11]) + Number(fields[12]), perSecond: Number(execFileSync('getconf', ['CLK_TCK'], { encoding: 'utf8' })) };
  }
  const [m, s] = execFileSync('ps', ['-o', 'cputime=', '-p', String(pid)], { encoding: 'utf8' }).trim().split(':').slice(-2).map(Number);
  return { ticks: (m * 60 + s) * 100, perSecond: 100 };
}

try {
  await runner.step('launch_app', () => launchFreshAppAndConnect(client, observer));
  await runner.step('widen_the_window', () => driver.setWindowBounds({ x: 0, y: 0, width: 1600, height: 1000 }));

  const root = cli('settings', 'get', 'notebook.root.effective').trim();
  const basename = `review-probe-${runner.runId}`;
  const file = path.join(root, `${basename}.md`);
  await runner.step('a_note_in_the_notebook', () => {
    fs.mkdirSync(root, { recursive: true });
    fs.writeFileSync(file, ORIGINAL, 'utf8');
    runner.registerCleanup('remove_the_note', () => fs.rmSync(file, { force: true }));
  });

  const id = crypto.randomUUID();
  const label = `reviewed-${runner.runId}`;
  const author = `notebook.editor.author.agent:${id}`;
  const waiting = (n) => driver.waitFor({ role: 'button', name: `${n} to review` }, { timeoutMs: 20_000 });
  const send = (prompt) => observer.send({ cmd: 'pty_input', id: observer.terminalOf(id), data: `${prompt}\r`, source: 'automation' });
  await runner.step('an_agent_that_edits_the_note_with_its_file_tool', async () => {
    const cwd = path.join(runner.sessionDir, 'review-agent');
    const writer = path.join(runner.runDir, 'agent-write.mjs');
    fs.writeFileSync(writer, [
      "import fs from 'node:fs';",
      'const [file, from, to] = process.argv.slice(2);',
      "fs.writeFileSync(file, fs.readFileSync(file, 'utf8').replace(from, to));",
    ].join('\n'), 'utf8');
    const readyFile = path.join(runner.runDir, 'collab-ready');
    const used = JSON.stringify({ session_id: id, cwd, tool_name: 'Edit', tool_input: { file_path: file } });
    const turn = (includes, from, to) => ({ includes, actions: [
      { type: 'exec', cmd: process.execPath, args: [writer, file, from, to] },
      { type: 'attn', args: ['_hook-tool-use'], input: used },
      { type: 'reply', text: 'Edited the note.', state: 'idle' }] });
    writeMockAgentFixture(cwd, {
      name: 'Reviewed',
      turns: [
        { includes: 'Invited you to collaborate', actions: [
          { type: 'exec', cmd: process.execPath, args: ['-e', `require('node:fs').writeFileSync(${JSON.stringify(readyFile)}, '1')`] },
          { type: 'reply', text: 'Ready.', state: 'idle' }] },
        turn('add the line', 'One step', `${ADDED} One step`),
        turn('cut the words', CUT, ''),
      ],
    });
    const spawned = observer.waitForMessage((m) => m.event === 'spawn_result' && m.id === id && m, 'the agent spawned', 60_000);
    observer.send({ cmd: 'spawn_session', id, agent: 'claude', cwd, profile_id: observer.profileId, placement: {}, label, cols: 100, rows: 30 });
    runner.assert((await spawned).success, 'spawn_session starts the agent');
    runner.registerCleanup('unregister_agent', () => observer.unregisterSession(id));
    await observer.waitFor(() => observer.terminalOf(id), 'the agent has a terminal', 30_000);
  });

  await runner.step('the_notebook_opens_the_note_with_its_outline', async () => {
    await driver.run('notebook.openFullscreen');
    runner.registerCleanup('close_the_notebook', () => driver.pressKey('escape'));
    await driver.run('file.open');
    await driver.typeInto({ key: 'notebook.finder.field' }, basename);
    await driver.pressKey('enter');
    const title = await driver.waitFor({ key: 'notebook.document.title' });
    runner.assert(title.name === basename, 'the note opens', title);
    await driver.click({ key: 'notebook.fold.tree' });
    await driver.waitFor({ key: 'notebook.outline.2' });
    runner.assert((await counter()) === null, 'nothing waits for review before the agent writes');
    runner.assert((await outlineWaits()).every((w) => !w), 'no section is marked before the agent writes');
  });

  await runner.step('start_collab_with_the_agent', async () => {
    await driver.click({ key: 'notebook.collab.button' });
    await driver.waitFor({ key: 'notebook.collab.menu' });
    const sessionKey = `notebook.collab.session.${id}`;
    const row = await driver.waitFor({ key: sessionKey });
    if (row.name?.startsWith('[ ]')) {
      await driver.click({ key: sessionKey });
    }
    await driver.click({ key: 'notebook.collab.start' });
    await driver.waitFor({ key: 'notebook.collab.rail' });
    await observer.waitFor(
      () => fs.existsSync(path.join(runner.runDir, 'collab-ready')),
      'the agent received the collab invite',
      15_000,
    );
  });

  await runner.step('the_agent_edits_arrive_marked_and_counted', async () => {
    send('add the line');
    await waiting(1);
    send('cut the words');
    await waiting(2);
    await driver.waitFor({ key: author });
    runner.assert(!read(file).includes(CUT) && read(file).includes(ADDED), 'the file holds both edits', read(file));
    runner.assert(JSON.stringify(await outlineWaits()) === '[false,true,true]', 'Why and How each hold an edit to review', await outlineWaits());
    await driver.atRest();
    await shot('marked');
  });

  await runner.step('the_next_review_key_reaches_each_edit_s_card', async () => {
    await driver.click({ key: 'notebook.editor' }, { allowMiss: true });
    await driver.pressKey('mod+up');
    await driver.pressKey(NEXT);
    await driver.waitFor({ key: CARD });
    const first = await cardSays();
    runner.assert(first.some((s) => s.includes(CUT.trim())), 'the first card is the cut in Why, quoting the words removed', first);
    runner.assert(first.includes('Revert'), 'an unreviewed edit offers Revert', first);
    await shot('card-cut');
    await driver.pressKey(NEXT);
    runner.assert(!(await cardSays()).some((s) => s.includes(CUT.trim())), 'the key moves on to the added line', await cardSays());
    runner.assert((await cardSays()).includes('Revert'), 'the added line offers Revert while unreviewed', await cardSays());
    await shot('card-added');
  });

  await runner.step('r_reviews_the_added_line', async () => {
    await driver.pressKey('r');
    await waiting(1);
    await driver.waitFor({ key: CARD }, { gone: true });
    runner.assert(JSON.stringify(await outlineWaits()) === '[false,true,false]', "How's dot clears and Why's stays", await outlineWaits());
    await driver.pressKey(NEXT);
    await driver.waitFor({ key: CARD });
    runner.assert((await cardSays()).some((s) => s.includes(CUT.trim())), 'the next-review key reaches only the cut now', await cardSays());
    await driver.pressKey('escape');
    await driver.waitFor({ key: CARD }, { gone: true });
    await driver.atRest();
    await shot('reviewed');
  });

  await runner.step('holding_alt_tints_every_author_s_text', async () => {
    await driver.holdKeys('alt');
    await driver.atRest();
    await shot('xray');
    await driver.holdKeys('');
    await driver.atRest();
  });

  await runner.step('revert_puts_back_the_cut_words', async () => {
    await driver.pressKey(NEXT);
    await driver.waitFor({ key: CARD });
    await driver.click({ key: `${CARD}.revert` });
    await observer.waitFor(() => read(file).includes(CUT), 'the revert reaches the file', 10_000);
    await driver.waitFor({ key: COUNTER }, { gone: true, timeoutMs: 20_000 });
    await driver.waitFor({ role: 'label', name: `We ship on Friday${CUT}.` });
    runner.assert(JSON.stringify(await outlineWaits()) === '[false,false,false]', 'no section holds an edit to review', await outlineWaits());
    runner.assert(read(file) === ORIGINAL.replace('One step', `${ADDED} One step`), 'the file keeps the reviewed line and the words put back', read(file));
    await driver.atRest();
    await shot('reverted');
  });

  await runner.step('nothing_repaints_while_idle', async () => {
    send('add the line');
    await waiting(1);
    const pid = client.readManifest().pid;
    await driver.atRest();
    const windows = [];
    for (let i = 0; i < WINDOWS; i++) {
      const before = cpuTicks(pid);
      const startedAt = Date.now();
      await new Promise((resolve) => setTimeout(resolve, IDLE_MS));
      const after = cpuTicks(pid);
      const ticks = after.ticks - before.ticks;
      windows.push({ ms: Date.now() - startedAt, ticks, perSecond: after.perSecond });
      if (ticks <= QUIET_TICKS) break;
    }
    runner.writeJson('idle-cpu.json', { pid, windows });
    const quietest = Math.min(...windows.map((w) => w.ticks));
    runner.assert(quietest <= QUIET_TICKS, `with a marked edit shown, a ${IDLE_MS / 1000} s window costs at most ${QUIET_TICKS} ticks`, { windows });
    await shot('idle');
  });

  await runner.finishSuccess({ sessionId: id, file });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
