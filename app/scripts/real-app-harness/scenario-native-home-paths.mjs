#!/usr/bin/env node
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { spawn, execFile } from 'node:child_process';
import { once } from 'node:events';
import { promisify } from 'node:util';
import { outpostSsh } from './outpostSsh.mjs';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore } from './common.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { MOCK_AGENT_MODEL, writeMockAgentFixture } from './mockAgent.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';

const options = parseCommonArgs(process.argv.slice(2));
const instance = currentHarnessInstance();
if (!instance) throw new Error('Home paths verification requires a named instance');
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-HOME-PATHS', tier: 'local', prefix: 'native-home-paths', allowRealAgents: false,
  metadata: { focus: 'Settings → Machines lists the home\'s paths that don\'t work on its machine, a move\'s check groups the paths on its target, a fix through the CLI clears the row live, and Fix with an agent hands the list to a crew member whose fix and pulse show on it' },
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
const label = (name = automationName) => `${name} · folder`;
const json = async (...args) => JSON.parse((await run([...args, '--json'])).stdout);
async function applyAutomation(name, folder) {
  const spec = path.join(root, `${name.replace(/\W+/g, '-')}.yaml`);
  fs.writeFileSync(spec, `api_version: attn.dev/automations/v1alpha1\nname: ${name}\ntrigger: {type: manual}\nprompt: Check the shop.\nlaunch: {driver: claude}\nlocation: {type: directory, path: ${JSON.stringify(folder)}}\n`);
  fs.mkdirSync(folder, { recursive: true });
  const { id } = await json('automation', 'apply', '--file', spec);
  runner.registerCleanup(`delete_automation_${id}`, () => run(['automation', 'delete', String(id)]));
  fs.rmSync(folder, { recursive: true, force: true });
  return id;
}
async function rowOf(name) {
  const listed = (await json('home', 'paths')).paths;
  const at = listed.findIndex((p) => p.record === 'automation' && p.name === name);
  runner.assert(at >= 0, `attn home paths lists ${name}`, listed);
  return `settings.machine.home.fix.${at}`;
}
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
  automationId = await applyAutomation(automationName, clone);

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

  await runner.step('fix_with_an_agent_hands_the_list_to_a_member_whose_fix_and_pulse_show_on_it', async () => {
    const [mended, left] = ['Scenario docs', 'Scenario blog'];
    const mendedId = await applyAutomation(mended, path.join(root, 'docs'));
    await applyAutomation(left, path.join(root, 'blog'));
    const leftRow = await rowOf(left);
    const member = `Mender${runner.runId.replace(/[^a-z0-9]/gi, '').slice(-6)}`;
    queueDaemonSettingRestore(observer, 'garden_v2_enabled');
    await run(['settings', 'set', 'garden_v2_enabled', 'true']);
    const desk = path.join(root, 'mender');
    const pulse = `Pointed ${mended} at ${kept}; the blog is next`;
    writeMockAgentFixture(desk, {
      name: 'Home paths fixer', minimumWorkingMs: 0,
      turns: [{ includes: 'moved: tended', actions: [
        { type: 'capture', name: 'seed', pattern: '(s-[a-z0-9]+) moved: tended' },
        { type: 'attn', args: ['agent', 'inbox'] },
        { type: 'attn', args: ['seed', 'show', '{{seed}}'] },
        { type: 'attn', args: ['automation', 'set', String(mendedId), '--path', `location.path=${kept}`] },
        { type: 'attn', args: ['seed', 'pulse', '{{seed}}', '-m', pulse] },
        { type: 'reply', text: 'Fixed one path.', state: 'idle' },
      ] }],
      defaultActions: [{ type: 'reply', text: 'Ready.', state: 'idle' }],
    });
    const created = await json('crew', 'create', member, '--agent', 'claude', '--profile', observer.profileId);
    runner.registerCleanup('retire_mender', () => run(['crew', 'retire', member, '--profile', observer.profileId]));
    await run(['crew', 'set', member, '--cwd', desk, '--agent', 'claude', '--model', MOCK_AGENT_MODEL, '--profile', observer.profileId]);
    await openMachines();
    await driver.waitFor({ key: `${leftRow}.name`, name: label(left) });
    runner.assert(!(await driver.find({ key: 'home-move.chief' })), 'nothing offers Ask the Chief');
    await driver.click({ key: `${fix}.agent.choose` });
    const item = `settings.machines.fix.agents.member.${created.id}`;
    await driver.waitFor({ key: item });
    await shot('04-fix-with-an-agent');
    await driver.click({ key: item });
    await driver.waitFor({ key: `${fix}.agent.who`, name: `${member} is fixing these` }, { timeoutMs: 30_000 });
    runner.registerFailureEvidence('mender_screen', async () => {
      const bound = (await json('crew', 'list', '--profile', observer.profileId)).members?.find((m) => m.id === created.id)?.binding_session;
      runner.assert(true, 'the member\'s session at failure', { bound });
      const peek = bound ? (await run(['agent', 'peek', bound]).catch((e) => e)).stdout : 'no session';
      const inbox = (await run(['seed', 'show', (await json('home', 'paths')).fix_seed ?? '']).catch((e) => e));
      fs.writeFileSync(path.join(runner.runDir, 'failure-mender.txt'), `${peek}\n---\n${inbox.stdout ?? ''}${inbox.stderr ?? ''}`);
    });
    const seed = (await json('home', 'paths')).fix_seed;
    runner.assert(Boolean(seed), 'attn home paths names the fix seed');
    runner.registerCleanup('wither_fix_seed', () => run(['seed', 'wither', seed, '--force', '-m', 'Scenario complete', '--profile', observer.profileId]));
    runner.registerCleanup('end_mender_session', async () => {
      const bound = (await json('crew', 'list', '--profile', observer.profileId)).members?.find((m) => m.id === created.id)?.binding_session;
      if (!bound || !observer.getSession(bound)) return;
      const desktop = observer.desktopOf(bound)?.id;
      await run(['handoff', '--session', bound, '-m', 'Home paths scenario finished.']);
      await observer.waitFor(() => !observer.getSession(bound), `${member}'s session to end`, 30_000);
      if (desktop) await observer.closeDesktop(desktop);
    });
    await driver.waitFor({ key: `${fix}.agent.pulse`, name: `“${pulse}”` }, { timeoutMs: 30_000 });
    const still = await rowOf(left);
    await driver.waitFor({ key: `${still}.name`, name: label(left) });
    const listed = (await json('home', 'paths')).paths;
    runner.assert(!listed.some((p) => p.record === 'automation' && p.id === String(mendedId)), 'the path the member fixed left the list', listed);
    const rows = await Promise.all(listed.map((_, i) => named(`${fix}.${i}.name`)));
    runner.assert(!rows.includes(label(mended)) && rows.includes(label(left)), 'the app dropped the fixed row without a reopen and kept the other', rows);
    runner.assert(!(await driver.find({ key: `${fix}.agent.choose` })), 'the agent\'s line replaces Fix with an agent');
    await shot('05-agent-fixing');
  });
  console.log(JSON.stringify(await runner.finishSuccess(), null, 2));
} catch (error) {
  await shot('failure').catch(() => {});
  console.error(JSON.stringify(await runner.finishFailure(error), null, 2));
  process.exitCode = 1;
}
