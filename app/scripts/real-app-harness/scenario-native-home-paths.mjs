#!/usr/bin/env node
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { spawn, execFile } from 'node:child_process';
import { once } from 'node:events';
import { promisify } from 'node:util';
import { outpostSsh } from './outpostSsh.mjs';
import { launchFreshAppAndConnect, parseCommonArgs } from './common.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';

const options = parseCommonArgs(process.argv.slice(2));
const instance = currentHarnessInstance();
if (!instance) throw new Error('Home paths verification requires a named instance');
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-HOME-PATHS', tier: 'local', prefix: 'native-home-paths', allowRealAgents: false,
  metadata: { focus: 'Settings → Machines lists the home\'s paths that don\'t work on its machine, a move\'s check groups the paths on its target, and a fix through the CLI clears the row live' },
});
const root = fs.mkdtempSync(path.join(os.platform() === 'darwin' ? '/private/tmp' : os.tmpdir(), 'attn-paths-'));
const ssh = await outpostSsh(root);
const env = instanceCliEnv(instance, ssh.env);
const exec = promisify(execFile);
const run = (args, childEnv = env) => exec(binary, args, { env: childEnv });
const binary = appCliInTree(options.appPath);
const client = new UiAutomationClient({ appPath: options.appPath, launchEnv: ssh.env });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
const OPEN_SETTINGS = process.platform === 'darwin' ? 'mod+,' : 'mod+shift+,';
const children = [];
const shot = (name) => driver.screenshot(path.join(runner.runDir, `${name}.png`));
const named = async (key) => (await driver.find({ key }))?.name ?? '';
const destination = 'scenario-paths-outpost';
const automationName = 'Scenario shop';
let studioId = '';
let automationId = 0;

function start(command, args, childEnv, stdio) {
  const child = spawn(command, args, { env: childEnv, stdio });
  children.push(child);
  return child;
}
async function port() {
  const server = net.createServer();
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const value = server.address().port;
  await new Promise((resolve) => server.close(resolve));
  return value;
}
const ours = (p) => p.record === 'automation' && p.id === String(automationId);
const label = () => `${automationName} · folder`;
async function openMachines() {
  if (!(await driver.find({ key: 'settings-dialog' }))) await driver.pressKey(OPEN_SETTINGS);
  await driver.waitFor({ key: 'settings-dialog' });
  await driver.click({ key: 'settings.nav.machines' });
  await driver.state('settings', { expect: { activeSection: 'machines' } });
}

runner.registerCleanup('remove_scratch', () => fs.rmSync(root, { recursive: true, force: true }));
runner.registerCleanup('stop_children', async () => {
  for (const child of children.toReversed()) {
    if (child.exitCode !== null || child.signalCode !== null) continue;
    const exited = once(child, 'exit');
    child.kill('SIGTERM');
    await exited;
  }
});
runner.registerCleanup('quit_app', () => client.quitApp());
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('close_ssh', () => ssh.close());
try {
  const data = path.join(root, 'outpost-data');
  fs.mkdirSync(data, { mode: 0o700 });
  const remoteEnv = instanceCliEnv(instance, {
    ATTN_DATA_DIR: data, ATTN_HARNESS_DATA_DIR: data, ATTN_HARNESS_NOTEBOOK_ROOT: path.join(data, 'notebook'),
    ATTN_WS_PORT: String(await port()), ATTN_DAEMON_READY_FD: '3',
    ATTN_HEADLESS_TASKS: 'off', ATTN_GITHUB_POLLING: 'off', ATTN_HARNESS_SKILL_SYNC: 'off',
    ATTN_TOOL_HOME: path.join(root, 'outpost-tools'),
  });
  const log = fs.openSync(path.join(runner.runDir, 'outpost.log'), 'w');
  const outpost = start(binary, ['daemon'], remoteEnv, ['ignore', log, log, 'pipe']);
  fs.closeSync(log);
  const [ready] = await once(outpost.stdio[3], 'data');
  runner.assert(ready.toString().includes('ready'), 'the outpost reported readiness', ready.toString());
  await ssh.route(destination, remoteEnv, binary);
  await run(['daemon', 'stop']);
  await launchFreshAppAndConnect(client, observer);
  await driver.setWindowBounds({ x: 0, y: 0, width: 1600, height: 1000 });
  runner.registerCleanup('remove_scenario_outpost', async () => {
    const owned = observer.outposts.find((item) => item.destination === destination);
    if (!owned) return;
    const removed = observer.waitForMessage((m) => m.event === 'outposts_updated' && !m.outposts.some((item) => item.id === owned.id), 'the scenario outpost removed');
    observer.send({ cmd: 'remove_outpost', id: owned.id });
    await removed;
  });
  const connected = observer.waitForMessage((m) => m.event === 'outposts_updated' && m.outposts.find((item) => item.destination === destination && item.state === 'connected'), 'the scenario outpost connected', observer.connectTimeoutMs);
  observer.send({ cmd: 'add_outpost', name: 'Studio', destination });
  studioId = (await connected).id;

  const clone = path.join(root, 'shop');
  const kept = path.join(root, 'kept');
  fs.mkdirSync(clone);
  fs.mkdirSync(kept);
  await exec('git', ['init', '-q', clone]);
  await exec('git', ['-C', clone, 'remote', 'add', 'origin', 'https://github.com/alice/shop.git']);
  const spec = path.join(root, 'shop.yaml');
  fs.writeFileSync(spec, `api_version: attn.dev/automations/v1alpha1\nname: ${automationName}\ntrigger: {type: manual}\nprompt: Check the shop.\nlaunch: {driver: claude}\nlocation: {type: directory, path: ${JSON.stringify(clone)}}\n`);
  automationId = JSON.parse((await run(['automation', 'apply', '--file', spec, '--json'])).stdout).id;
  runner.registerCleanup('delete_scenario_automation', () => run(['automation', 'delete', String(automationId)]));
  fs.rmSync(clone, { recursive: true, force: true });

  const fix = 'settings.machine.home.fix';
  let fixRow = '';
  await runner.step('the_home_lists_the_path_that_does_not_work_on_its_machine', async () => {
    const listed = JSON.parse((await run(['home', 'paths', '--json'])).stdout).paths;
    const at = listed.findIndex(ours);
    runner.assert(at >= 0 && listed[at].path === clone && listed[at].field === 'location.path' && listed[at].fix === `attn automation set ${automationId} --path location.path=<folder>`, 'attn home paths lists the path with its fix', listed);
    fixRow = `${fix}.${at}`;
    await openMachines();
    await driver.waitFor({ key: `${fixRow}.name`, name: label() });
    runner.assert((await named(`${fix}.title`)).endsWith(`· ${listed.length}`), 'the list counts its paths', listed);
    runner.assert((await named(`${fixRow}.path`)) === clone, 'the row names the folder the automation points at');
    runner.assert((await named(`${fixRow}.effect`)) === `${automationName}'s runs fail.`, 'the row says what breaks');
    runner.assert(Boolean(await driver.find({ key: `${fixRow}.choose` })), 'the row offers Choose folder…');
    await shot('01-fix-list');
  });

  await runner.step('the_check_groups_the_paths_on_the_target', async () => {
    const row = `settings.machine.${studioId}`;
    await driver.click({ key: row });
    await driver.click({ key: `${row}.move` });
    const checkedRun = await run(['home', 'move', '--check', 'Studio', '--json']).catch((failedCheck) => failedCheck);
    const checked = JSON.parse(checkedRun.stdout);
    runner.assert(checked.step === 'checked' || checked.step === 'refused', 'attn home move --check answers the checks', checked);
    const missing = checked.paths.filter((p) => p.state === 'missing');
    const at = missing.findIndex(ours);
    runner.assert(at >= 0 && !checked.paths.some((p) => ours(p) && p.state !== 'missing'), 'the check finds the path missing on the target', checked.paths);
    await driver.waitFor({ key: `${row}.move.paths.missing.${at}.name`, name: label() });
    runner.assert((await named(`${row}.move.paths.title`)).toLowerCase() === 'paths on studio', 'the check titles the paths with the target');
    runner.assert((await named(`${row}.move.paths.missing`)).includes(`${missing.length} won’t work on Studio until you fix`), 'the check counts the paths that won\'t work there');
    runner.assert((await named(`${row}.move.paths.missing.${at}.effect`)) === `${automationName}'s runs fail.`, 'the check says what breaks');
    for (const [state, key] of [['follows', 'follows'], ['same', 'same']]) {
      const count = checked.paths.filter((p) => p.state === state).length;
      const shown = await named(`${row}.move.paths.${key}`);
      runner.assert(count === 0 ? shown === '' : shown.startsWith(`✓ ${count} `), `the check counts the paths that ${state === 'follows' ? 'follow to the Notebook copy' : 'stay'}`, { count, shown });
    }
    await shot('02-check-groups');
    await driver.click({ key: `${row}.move.cancel` });
    await driver.waitFor({ key: `${row}.move.paths.missing` }, { gone: true });
  });

  await runner.step('a_fix_from_the_cli_clears_the_row_live', async () => {
    await run(['automation', 'set', String(automationId), '--path', `location.path=${kept}`]);
    await driver.waitFor({ key: `${fixRow}.name`, name: label() }, { gone: true });
    const listed = JSON.parse((await run(['home', 'paths', '--json'])).stdout).paths;
    runner.assert(!listed.some(ours), 'attn home paths no longer lists it', listed);
    await shot('03-fixed');
  });
  console.log(JSON.stringify(await runner.finishSuccess(), null, 2));
} catch (error) {
  await shot('failure').catch(() => {});
  console.error(JSON.stringify(await runner.finishFailure(error), null, 2));
  process.exitCode = 1;
}
