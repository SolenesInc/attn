#!/usr/bin/env node
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import crypto from 'node:crypto';
import { spawn, execFile } from 'node:child_process';
import { once } from 'node:events';
import { promisify } from 'node:util';
import { outpostSsh } from './outpostSsh.mjs';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore, writeDaemonSettings } from './common.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { stepClock } from './stepClock.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';

const options = parseCommonArgs(process.argv.slice(2));
const instance = currentHarnessInstance();
if (!instance) throw new Error('The launch tile scenario requires a named instance');
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-LAUNCH-TILE', tier: 'local', prefix: 'native-launch-tile', allowRealAgents: false,
  metadata: { focus: 'A launching session draws a launch tile: a shell held on a stopped outpost lists its steps with the stall on the running step until its terminal replaces the tile, and a failed launch shows its error and retries into its terminal' },
});
const root = fs.mkdtempSync(path.join(os.platform() === 'darwin' ? '/private/tmp' : os.tmpdir(), 'attn-lt-'));
const ssh = await outpostSsh(root);
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const homeClock = await stepClock(path.join(root, 'home-clock.sock'), observer.connectTimeoutMs);
const client = new UiAutomationClient({ appPath: options.appPath, launchEnv: { ...ssh.env, ...homeClock.env } });
const driver = createWindowDriver({ appPath: options.appPath, client });
const binary = appCliInTree(options.appPath);
const exec = promisify(execFile);
const env = instanceCliEnv(instance, ssh.env);
const run = (command, args, childEnv = env) => exec(command, args, { env: childEnv });
const shot = (name) => driver.screenshot(path.join(runner.runDir, `${name}.png`));
const named = async (target) => (await driver.find(target))?.name ?? '';
const created = [];
const destination = 'scenario-launch-outpost';

async function port() {
  const server = net.createServer();
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const value = server.address().port;
  await new Promise((resolve) => server.close(resolve));
  return value;
}
const studio = () => observer.outposts.find((item) => item.destination === destination);
const receive = (predicate) => observer.waitForMessage((event) => event.event === 'outposts_updated' && predicate(event.outposts.find((item) => item.destination === destination)) && event, 'outpost state', observer.connectTimeoutMs);
/** Runs `work` with outposts on and leaves outposts_enabled as it was: the runner restores settings before cleanups run. */
async function withOutpostsOn(work) {
  const was = observer.getSetting('outposts_enabled') || '';
  if (was === 'true') return work();
  await run(binary, ['settings', 'set', 'outposts_enabled', 'true']);
  try {
    return await work();
  } finally {
    await writeDaemonSettings([{ key: 'outposts_enabled', value: was }]);
  }
}
async function removeOutpost() {
  const owned = studio();
  if (!owned) return;
  await withOutpostsOn(async () => {
    const removed = receive((row) => !row);
    observer.send({ cmd: 'remove_outpost', id: owned.id });
    await removed;
  });
}
/** Starts a session that the daemon places first, and resolves its pane before the launch ends. */
async function launch(fields, desktopId) {
  const id = crypto.randomUUID();
  const result = observer.waitForMessage((m) => m.event === 'spawn_result' && m.id === id && m, `the launch of ${fields.label}`, 120_000);
  observer.send({ cmd: 'spawn_session', id, profile_id: observer.profileId, placement: { desktop_id: desktopId }, cols: 100, rows: 30, ...fields });
  created.push(id);
  const pane = await observer.waitFor(() => observer.desktop(desktopId)?.panes.find((p) => p.session_id === id), `a pane for ${fields.label}`, 30_000);
  return { id, pane: pane.pane_id, desktop: desktopId, result };
}
const runtimeOf = (tile) => observer.waitFor(() => observer.desktop(tile.desktop)?.panes.find((p) => p.pane_id === tile.pane && p.runtime_id)?.runtime_id, `the terminal of ${tile.id}`, 30_000);
const step = (tile, i) => ({ key: `launch.${tile.id}.step.${i}` });

runner.registerFailureEvidence('failure-native.png', () => driver.screenshot(path.join(runner.runDir, 'failure-native.png')));
runner.registerFailureEvidence('failure-tree.json', async () => runner.writeJson('failure-tree.json', await driver.tree()));
runner.registerCleanup('remove_scratch', () => fs.rmSync(root, { recursive: true, force: true }));
runner.registerCleanup('close_clock', () => homeClock.close());
const children = [];
runner.registerCleanup('stop_children', async () => {
  for (const child of children) {
    if (child.exitCode !== null || child.signalCode !== null) continue;
    const exited = once(child, 'exit');
    child.kill('SIGCONT');
    child.kill('SIGTERM');
    await exited;
  }
});
runner.registerCleanup('stop_home_daemon', () => run(binary, ['daemon', 'stop']));
runner.registerCleanup('quit_app', () => client.quitApp());
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('close_ssh', () => ssh.close());
try {
  const outpostData = path.join(root, 'outpost');
  fs.mkdirSync(outpostData, { mode: 0o700 });
  runner.registerCleanup('save_outpost_log', () => {
    const source = path.join(outpostData, 'daemon.log');
    if (fs.existsSync(source)) fs.copyFileSync(source, path.join(runner.runDir, 'outpost-daemon.log'));
  });
  const outpostEnv = instanceCliEnv(instance, {
    ATTN_DATA_DIR: outpostData, ATTN_HARNESS_DATA_DIR: outpostData,
    ATTN_HARNESS_NOTEBOOK_ROOT: path.join(outpostData, 'notebook'), ATTN_WS_PORT: String(await port()), ATTN_DAEMON_READY_FD: '3',
    ATTN_HEADLESS_TASKS: 'off', ATTN_GITHUB_POLLING: 'off', ATTN_HARNESS_SKILL_SYNC: 'off',
    ATTN_TOOL_HOME: path.join(root, 'outpost-tools'),
  });
  const log = fs.openSync(path.join(runner.runDir, 'outpost.log'), 'w');
  const outpost = spawn(binary, ['daemon'], { env: outpostEnv, stdio: ['ignore', log, log, 'pipe'] });
  children.push(outpost);
  fs.closeSync(log);
  const [ready] = await once(outpost.stdio[3], 'data');
  runner.assert(ready.toString().includes('ready'), 'outpost reported readiness', ready.toString());
  await ssh.route(destination, outpostEnv, binary);
  await client.quitApp();
  await run(binary, ['daemon', 'stop']);
  await launchFreshAppAndConnect(client, observer);
  await driver.setWindowBounds({ x: 0, y: 0, width: 1600, height: 1000 });
  for (const [key, value] of [['launch_tile_enabled', 'true'], ['outposts_enabled', 'true'], ['queue_mode_enabled', 'false']]) {
    queueDaemonSettingRestore(observer, key);
    await run(binary, ['settings', 'set', key, value]);
  }
  await removeOutpost();
  runner.registerCleanup('remove_outpost', removeOutpost);
  runner.registerCleanup('continue_outpost', () => outpost.kill('SIGCONT'));
  const connected = receive((row) => row?.state === 'connected' && row.notebook?.state === 'in_sync');
  observer.send({ cmd: 'add_outpost', name: 'Studio', destination });
  await connected;

  const slot = [1, 2, 3, 4, 5, 6, 7, 8, 9].find((n) => !observer.desktops.some((d) => d.shortcut_slot === n));
  const made = await observer.profileCommand('desktop_create', { profile_id: observer.profileId, shortcut_slot: slot });
  const desktopId = made.desktops?.[0]?.id;
  runner.assert(desktopId, 'the scenario makes its own desktop', made);
  runner.registerCleanup('close_scenario_desktop', () => observer.closeDesktop(desktopId));
  const startedOn = observer.currentDesktopId();
  if (startedOn) runner.registerCleanup('restore_current_desktop', () => observer.returnToDesktop(startedOn));
  await observer.returnToDesktop(desktopId);
  await driver.click({ key: `sidebar.desktop.${desktopId}` });
  /** Closes the sessions the scenario started, the held one through its outpost. */
  const closeCreated = async () => {
    const open = created.filter((id) => observer.getSession(id));
    if (open.length === 0) return;
    outpost.kill('SIGCONT');
    const reconnected = observer.getSetting('outposts_enabled') !== 'true' && receive((row) => row?.state === 'connected');
    await withOutpostsOn(async () => {
      await reconnected;
      for (const id of open) observer.send({ cmd: 'unregister', id });
      await observer.waitFor(() => open.every((id) => !observer.getSession(id)), 'the scenario\'s sessions closed', 30_000);
    });
  };
  runner.registerCleanup('close_created_sessions', closeCreated);

  await runner.step('a_held_launch_lists_its_steps_then_its_terminal_replaces_the_tile', async () => {
    const cwd = path.join(fs.realpathSync(root), 'held');
    fs.mkdirSync(cwd);
    outpost.kill('SIGSTOP');
    const tile = await launch({ agent: 'shell', host: 'Studio', cwd, label: 'Held shell' }, desktopId);
    await driver.waitFor({ key: `launch.${tile.id}` });
    await driver.waitFor(step(tile, 1));
    runner.assert((await named(step(tile, 0))).endsWith(', done'), 'the step that reached the outpost is done', await named(step(tile, 0)));
    runner.assert((await named(step(tile, 1))) === 'Start the shell, running', 'the held step is running', await named(step(tile, 1)));
    runner.assert(observer.getSession(tile.id)?.launch, 'the session is still launching', observer.getSession(tile.id));
    await driver.waitFor({ key: `launch.${tile.id}.step.1.time` });
    await shot('01-held-steps');
    const stalled = receive((row) => row?.state === 'stalled');
    await homeClock.advance('3s');
    await stalled;
    const warning = await driver.waitFor({ key: `launch.${tile.id}.step.1.warning` });
    runner.assert(warning.name === 'Studio not responding', 'the stalled outpost shows on the running step', warning);
    await shot('02-held-stalled');
    outpost.kill('SIGCONT');
    const started = await tile.result;
    runner.assert(started.success, 'the held shell starts once the outpost answers', started);
    const runtime = await runtimeOf(tile);
    await driver.waitFor({ key: `launch.${tile.id}` }, { gone: true });
    await driver.state(`terminal:${runtime}`, { includes: 'held', timeoutMs: 30_000 });
    await shot('03-held-first-prompt');
    await driver.typeInto(null, 'printf "LAUNCHED_%s\\n" ok');
    await driver.pressKey('Enter');
    await driver.state(`terminal:${runtime}`, { includes: 'LAUNCHED_ok', timeoutMs: 30_000 });
    await shot('03-held-terminal');
  });

  await runner.step('a_failed_launch_retries_into_its_terminal', async () => {
    const cwd = path.join(fs.realpathSync(root), 'later');
    const tile = await launch({ agent: 'shell', cwd, label: 'Later shell' }, desktopId);
    runner.assert(!(await tile.result).success, 'a launch into a missing folder fails');
    const failed = await driver.waitFor({ key: `launch.${tile.id}.failed` });
    runner.assert(failed.name.includes(cwd), 'the failure names the missing folder', failed);
    runner.assert((await named(step(tile, 0))) === 'Start the shell, failed', 'the failed step is marked failed');
    await shot('04-failed');
    fs.mkdirSync(cwd);
    await driver.click({ key: `launch.${tile.id}.retry` });
    const runtime = await runtimeOf(tile);
    await driver.waitFor({ key: `launch.${tile.id}` }, { gone: true });
    await driver.typeInto(null, 'printf "RETRIED_%s\\n" ok');
    await driver.pressKey('Enter');
    await driver.state(`terminal:${runtime}`, { includes: 'RETRIED_ok', timeoutMs: 30_000 });
    await shot('05-retried-terminal');
  });

  await closeCreated();
  await runner.finishSuccess({ desktopId });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
