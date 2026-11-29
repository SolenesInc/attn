#!/usr/bin/env node

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import { MOCK_AGENT_MODEL, writeMockAgentFixture } from './mockAgent.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const options = parseCommonArgs(process.argv.slice(2));
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-WAITING-SECTION', tier: 'tier2-local-mock-agent', prefix: 'native-waiting-section',
  metadata: { focus: "Home's Sessions view lists a delegate that closed into a wait under Waiting, draws nothing while idle, and Wake now resumes the delegate and moves its row under Ended waits" },
});
const instance = currentHarnessInstance();
const attn = (...args) => execFileSync(appCliInTree(options.appPath), args, { encoding: 'utf8', env: instanceCliEnv(instance) });
const client = new UiAutomationClient({ appPath: options.appPath });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('quit_app', () => client.quitApp());
runner.registerFailureEvidence('native_screenshot', () => driver.screenshot(path.join(runner.runDir, 'failure-native.png')));
runner.registerFailureEvidence('native_tree', async () => runner.writeJson('failure-tree.json', await driver.tree()));

const NOTE = 'Merge once CI is green';
const NAME = 'Merge the release';
const SESSIONS_TILE = 'tile.tile-view-sessions';
/** Receipt: Home with a wait shown spent 1 tick in 20 s (0.05% of a core) on attn-linux under Xvfb. */
const IDLE_CPU_SHARE = 0.02;
const IDLE_MS = 20_000;
const created = [];
const shot = (name) => driver.screenshot(path.join(runner.runDir, `${name}.png`));

function nodesWhere(node, test, found = []) {
  if (node && test(node)) found.push(node);
  for (const child of node?.children ?? []) nodesWhere(child, test, found);
  return found;
}

const subtitled = (start) => (row) => nodesWhere(row, (part) => part.key === `${row.key}.subtitle` && part.name?.startsWith(start)).length > 0;
const waitingFor = (seed) => ({ list: 'Waiting', row: subtitled(`${seed} `) });
const endedWoken = { list: 'Ended waits', row: (row) => row.name?.endsWith(`: ${NOTE}`) && subtitled('Woken now · woke ')(row) };

function waitRow(tree, { list, row }) {
  const [tile] = nodesWhere(tree, (n) => n.key === SESSIONS_TILE);
  const lists = nodesWhere(tile, (n) => n.role === 'list' && n.name === list);
  const rows = lists.flatMap((l) => nodesWhere(l, (n) => /\.row\.\d+$/.test(n.key ?? '') && row(n)));
  if (rows.length !== 1) return null;
  const parts = nodesWhere(rows[0], () => true);
  return {
    key: rows[0].key,
    title: rows[0].name,
    said: parts.filter((n) => n.role !== 'button').map((n) => n.name).filter(Boolean),
    controls: Object.fromEntries(parts.filter((n) => n.role === 'button' && n.name && n !== rows[0]).map((n) => [n.name, n.key])),
  };
}

async function rowNow(which, test, description) {
  const tree = await driver.tree();
  const row = waitRow(tree, which);
  if (!row || !test(row)) {
    runner.writeJson(`tree-${description.replace(/\W+/g, '-')}.json`, tree);
    throw new Error(`no ${description}: ${JSON.stringify(row)}`);
  }
  return row;
}

function cpuTicks(pid) {
  if (process.platform === 'linux') {
    const fields = fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' ');
    return { ticks: Number(fields[11]) + Number(fields[12]), perSecond: Number(execFileSync('getconf', ['CLK_TCK'], { encoding: 'utf8' })) };
  }
  const [m, s] = execFileSync('ps', ['-o', 'cputime=', '-p', String(pid)], { encoding: 'utf8' }).trim().split(':').slice(-2).map(Number);
  return { ticks: (m * 60 + s) * 100, perSecond: 100 };
}

const paneOf = (sessionId) => observer.desktopOf(sessionId)?.panes.find((p) => p.session_id === sessionId)?.pane_id;

try {
  await runner.step('launch_app', () => launchFreshAppAndConnect(client, observer));
  await runner.step('widen_the_window', () => driver.setWindowBounds({ x: 0, y: 0, width: 1600, height: 1000 }));

  let tender;
  let seed;
  let homeId;
  await runner.step('a_delegate_closes_into_a_wait', async () => {
    fs.mkdirSync(runner.sessionDir, { recursive: true });
    writeMockAgentFixture(runner.sessionDir, {
      name: 'Waiting tender',
      resumable: true,
      turns: [
        { includes: 'go wait', actions: [
          { type: 'capture', name: 'seed', pattern: '(s-[a-z0-9]+)' },
          { type: 'attn', args: ['seed', 'wait', '{{seed}}', '-m', NOTE, '--in', '6h'] }] },
        { includes: NOTE, actions: [
          { type: 'attn', args: ['agent', 'inbox'] },
          { type: 'reply', text: 'Woken; merging now.', state: 'idle' }] },
      ],
    });
    const before = observer.currentDesktopId();
    if (before) runner.registerCleanup('restore_current_desktop', () => observer.returnToDesktop(before));
    const desktop = await observer.createDesktop();
    runner.registerCleanup('close_desktop', () => observer.closeDesktop(desktop.id));
    runner.registerCleanup('close_sessions', () => observer.unregisterMatchingSessions((s) => created.includes(s.id)));
    const source = crypto.randomUUID();
    const spawned = observer.waitForMessage((m) => m.event === 'spawn_result' && m.id === source && m, 'the source shell spawned', 30_000);
    observer.send({ cmd: 'spawn_session', id: source, agent: 'shell', cwd: runner.sessionDir, profile_id: observer.profileId, placement: { desktop_id: desktop.id }, label: 'Waiting setup', cols: 100, rows: 30 });
    runner.assert((await spawned).success, 'the source shell starts');
    created.push(source);
    const output = attn('delegate', '--source-session', source, '--agent', 'codex', '--model', MOCK_AGENT_MODEL,
      '--brief', 'Merge the release when CI is green.', '--cwd', runner.sessionDir, '--name', NAME);
    const result = JSON.parse(output.slice(output.indexOf('{')));
    tender = result.session_id;
    seed = result.seed_id;
    created.push(tender);
    await observer.waitFor(() => paneOf(tender), 'the delegate placed', 30_000);
    runner.registerCleanup('clear_the_wait', () => { try { attn('seed', 'wait', seed, '--clear'); } catch {} });
    observer.send({ cmd: 'pty_input', id: observer.terminalOf(tender), data: `go wait ${seed}\r`, source: 'automation' });
    await observer.waitFor(() => !observer.getSession(tender), 'the delegate closes to wait', 30_000);
  });

  await runner.step('home_lists_the_wait_under_waiting', async () => {
    queueDaemonSettingRestore(observer, 'views_enabled');
    observer.send({ cmd: 'set_setting', key: 'views_enabled', value: 'true' });
    homeId = (await observer.waitFor(() => observer.desktops.find((d) => d.kind === 'home'), 'the Home desktop listed')).id;
    await driver.run('session.goToDashboard');
    await observer.waitFor(() => observer.currentDesktopId() === homeId, 'Home current');
    await driver.waitFor({ key: SESSIONS_TILE });
    await driver.waitFor({ role: 'button', name: 'Wake now' }, { timeoutMs: 30_000 });
    const row = await rowNow(waitingFor(seed), (r) => r.controls['Wake now'], 'the Waiting row with Wake now');
    runner.assert(row.title.endsWith(`: ${NOTE}`), 'the row says who waits and the note', row);
    runner.assert(row.said.some((s) => s.startsWith(`${seed} ${NAME}`) && s.endsWith('resumes its closed session')),
      'the row names the seed and how the wake reaches the closed delegate', row);
    runner.assert(row.said.includes('in 6h') || row.said.includes('in 5h'), 'the row says how long until the deadline', row);
    runner.assert(Object.keys(row.controls).sort().join() === 'Cancel,Wake now', 'the row offers Wake now and Cancel', row);
    await driver.atRest();
    await shot('waiting');
  });

  await runner.step('nothing_repaints_while_idle', async () => {
    const pid = client.readManifest().pid;
    await driver.atRest();
    const before = cpuTicks(pid);
    const startedAt = Date.now();
    await new Promise((resolve) => setTimeout(resolve, IDLE_MS));
    const after = cpuTicks(pid);
    const share = (after.ticks - before.ticks) / after.perSecond / ((Date.now() - startedAt) / 1000);
    runner.writeJson('idle-cpu.json', { pid, idleMs: Date.now() - startedAt, ticks: after.ticks - before.ticks, perSecond: after.perSecond, share });
    runner.assert(share < IDLE_CPU_SHARE, `the app spends under ${IDLE_CPU_SHARE * 100}% of a core while Home with a wait is shown`, { share });
    await shot('waiting-idle');
  });

  await runner.step('wake_now_resumes_the_delegate_and_the_row_ends', async () => {
    const row = await rowNow(waitingFor(seed), (r) => r.controls['Wake now'], 'the Waiting row');
    await driver.click({ key: row.controls['Wake now'] });
    await observer.waitFor(() => observer.getSession(tender), 'Wake now resumes the delegate', 60_000);
    await driver.waitFor({ key: row.controls['Wake now'] }, { gone: true, timeoutMs: 60_000 });
    const ended = await rowNow(endedWoken, () => true, 'the row under Ended waits, woken now');
    runner.assert(!ended.controls['Wake now'] && !ended.controls.Cancel, 'the ended row offers no wake or cancel', ended);
    await driver.atRest();
    await shot('woken');
  });

  await runner.finishSuccess({ sessions: created, seed });
} catch (error) {
  await runner.finishFailure(error, { sessions: created });
  process.exitCode = 1;
}
