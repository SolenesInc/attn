#!/usr/bin/env node

import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawn, execFile } from 'node:child_process';
import { once } from 'node:events';
import { promisify } from 'node:util';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { assertFreshWorldTargetSafe } from './freshWorld.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import {
  MOCK_SIGMA_MODEL, MOCK_SIGMA_PID, MOCK_SIGMA_SIGN_IN_CODE, recordedRuns, releaseMockSigmaInstall, writeMockSigmaAccounts, writeMockSigmaFixture,
} from './mockSigma.mjs';
import { outpostSsh } from './outpostSsh.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const fixtures = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../native/crates/attn-app/tests/fixtures/chat');
const QUICK = recordedRuns(path.join(fixtures, 'link-lab-runs.json')).find((run) => run.id === 'quick');
const ANSWER = 'e10118.0';
const PROMPT = 'fix the Total functions';
const PICKER = 'settings.route-picker';
const FILTER = `${PICKER}.filter`;
const SETUP = `${PICKER}.setup`;
const OUTPOST = 'Studio';
// One provider per journey, so each starts from the state it needs on each machine.
const JOURNEYS = [
  { name: 'signed-in', provider: { id: 'anthropic', name: 'Claude', status: 'ready', account: 'scenario@example.com' } },
  { name: 'signed-out', provider: { id: 'openai', name: 'ChatGPT', status: 'signed_out', account: 'scenario@example.com' } },
  { name: 'not-installed', provider: { id: 'agy', name: 'Antigravity', status: 'not_installed', canInstall: true, account: 'scenario@example.com' } },
];

function nodes(node) {
  return [node, ...(node.children ?? []).flatMap(nodes)];
}

function focusedKey(tree) {
  return nodes(tree).find((node) => node.states?.includes('focused'))?.key;
}

// The recorded run, on a conversation whose model is the journey's provider's.
function runOn(provider) {
  return { ...QUICK, first: { ...QUICK.first, state: { ...QUICK.first.state, model: { provider, model: MOCK_SIGMA_MODEL.id } } } };
}

// Bound here and handed to the outpost's daemon, as the Go stack worlds do: a port freed for the
// daemon to bind again can be taken first by any process on a busy machine.
async function wsListener() {
  const server = net.createServer();
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return server;
}

const options = parseCommonArgs(process.argv.slice(2));
const instance = currentHarnessInstance();
assertFreshWorldTargetSafe({ instance, appPath: options.appPath });
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-CHAT-SIGN-IN', tier: 'tier2-local-mock-agent', prefix: 'native-chat-sign-in',
  metadata: { focus: 'A Sigma chat started from the launcher reaches its first answer by keyboard, on the home and on an outpost: signed in it sends at once; signed out the new chat opens the model picker on the provider\'s setup, Return signs in in a terminal on the chat\'s machine and lands on the models, Return picks one and the first prompt sends; not installed Return downloads it there first' },
});
// Short, as Sigma's socket goes under it and a socket path holds at most 104 bytes on macOS.
const root = fs.mkdtempSync(path.join(os.platform() === 'darwin' ? '/private/tmp' : os.tmpdir(), 'attn-cs-'));
const homeTools = path.join(root, 'ht');
const outpostTools = path.join(root, 'ot');
const sigmaHome = { home: path.join(homeTools, '.sigma'), outpost: path.join(outpostTools, '.sigma') };
process.env.ATTN_TOOL_HOME = homeTools;
for (const home of Object.values(sigmaHome)) writeMockSigmaAccounts(home, JOURNEYS.map((j) => j.provider));
const ssh = await outpostSsh(root);
const client = new UiAutomationClient({ appPath: options.appPath, launchEnv: ssh.env });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
const binary = appCliInTree(options.appPath);
const exec = promisify(execFile);
const env = instanceCliEnv(instance, ssh.env);
const destination = 'scenario-chat-outpost';
const children = [];
const created = [];
let shots = 0;
const shot = (name) => driver.screenshot(path.join(runner.runDir, `${String(++shots).padStart(2, '0')}-${name}.png`));
const named = async (target) => (await driver.find(target))?.name ?? '';
const part = (name) => ({ key: `${SETUP}.${name}` });
const inTree = async (key) => nodes(await driver.tree()).find((node) => node.key === key);

runner.registerCleanup('remove_scratch', () => fs.rmSync(root, { recursive: true, force: true }));
runner.registerCleanup('stop_mock_sigmas', () => {
  for (const home of Object.values(sigmaHome)) {
    const pidFile = path.join(home, MOCK_SIGMA_PID);
    if (!fs.existsSync(pidFile)) continue;
    try {
      process.kill(Number(fs.readFileSync(pidFile, 'utf8')), 'SIGTERM');
    } catch (error) {
      if (error.code !== 'ESRCH') throw error;
    }
  }
});
runner.registerCleanup('stop_children', async () => {
  for (const child of children) {
    if (child.exitCode !== null || child.signalCode !== null) continue;
    const exited = once(child, 'exit');
    child.kill('SIGTERM');
    await exited;
  }
});
runner.registerCleanup('stop_home_daemon', () => exec(binary, ['daemon', 'stop'], { env }));
runner.registerCleanup('quit_app', () => client.quitApp());
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('close_ssh', () => ssh.close());
runner.registerFailureEvidence('native_screenshot', () => driver.screenshot(path.join(runner.runDir, 'failure-native.png')));
runner.registerFailureEvidence('native_tree', async () => runner.writeJson('failure-tree.json', await driver.tree()));

const studio = () => observer.outposts.find((item) => item.destination === destination);
const outpostState = (predicate) => observer.waitForMessage((event) => event.event === 'outposts_updated' && predicate(event.outposts.find((item) => item.destination === destination)) && event, 'outpost state', 60_000);
async function removeOutpost() {
  const owned = studio();
  if (!owned) return;
  const removed = outpostState((row) => !row);
  observer.send({ cmd: 'remove_outpost', id: owned.id });
  await removed;
}

async function type(text) {
  await driver.pressKey(text[0]);
  await driver.typeInto(null, text.slice(1));
}

try {
  await runner.step('start_an_outpost_and_the_app_with_their_own_tool_homes', async () => {
    const outpostData = path.join(root, 'outpost');
    fs.mkdirSync(outpostData, { mode: 0o700 });
    runner.registerCleanup('save_outpost_log', () => {
      const source = path.join(outpostData, 'daemon.log');
      if (fs.existsSync(source)) fs.copyFileSync(source, path.join(runner.runDir, 'outpost-daemon.log'));
    });
    const ws = await wsListener();
    const outpostEnv = instanceCliEnv(instance, {
      ATTN_DATA_DIR: outpostData, ATTN_HARNESS_DATA_DIR: outpostData,
      ATTN_HARNESS_NOTEBOOK_ROOT: path.join(outpostData, 'notebook'), ATTN_WS_PORT: String(ws.address().port), ATTN_DAEMON_READY_FD: '3',
      ATTN_HEADLESS_TASKS: 'off', ATTN_GITHUB_POLLING: 'off', ATTN_HARNESS_SKILL_SYNC: 'off',
      ATTN_TOOL_HOME: outpostTools,
    });
    const log = fs.openSync(path.join(runner.runDir, 'outpost.log'), 'w');
    const outpost = spawn(binary, ['daemon'], { env: { ...outpostEnv, ATTN_HARNESS_WS_LISTENER_FD: '4' }, stdio: ['ignore', log, log, 'pipe', ws._handle.fd] });
    children.push(outpost);
    fs.closeSync(log);
    ws.close();
    const [ready] = await once(outpost.stdio[3], 'data');
    runner.assert(ready.toString().trim() === 'ready', 'the outpost reports readiness', ready.toString());
    await ssh.route(destination, outpostEnv, binary);
    await client.quitApp();
    await exec(binary, ['daemon', 'stop'], { env });
    await launchFreshAppAndConnect(client, observer);
    await driver.setWindowBounds({ x: 0, y: 0, width: 1600, height: 1000 });
    for (const [key, value] of [['sigma_enabled', 'true'], ['queue_mode_enabled', 'false']]) {
      queueDaemonSettingRestore(observer, key);
      observer.send({ cmd: 'set_setting', key, value });
      await observer.waitFor(() => observer.getSetting(key) === value, `${key} is ${value}`);
    }
    for (const key of ['new_session_agent', 'chat_model_sigma', 'chat_effort_sigma']) queueDaemonSettingRestore(observer, key);
    await removeOutpost();
    runner.registerCleanup('remove_outpost', removeOutpost);
    const connected = outpostState((row) => row?.state === 'connected');
    observer.send({ cmd: 'add_outpost', name: OUTPOST, destination });
    await connected;
  });

  const startedOn = observer.currentDesktopId();
  if (startedOn) runner.registerCleanup('restore_current_desktop', () => observer.returnToDesktop(startedOn));
  let desktop;
  await runner.step('an_empty_desktop_shows_the_launcher', async () => {
    const taken = new Set(observer.desktops.map((d) => d.shortcut_slot).filter(Boolean));
    const slot = [1, 2, 3, 4, 5, 6, 7, 8, 9].find((n) => !taken.has(n));
    runner.assert(slot, 'a desktop slot is free for the scenario', observer.describeArrangement());
    const result = await observer.profileCommand('desktop_create', { profile_id: observer.profileId, shortcut_slot: slot });
    desktop = result.desktops?.[0]?.id;
    runner.assert(desktop, 'desktop_create makes a desktop', result);
    runner.registerCleanup('close_desktop', () => observer.closeDesktop(desktop));
    await observer.waitFor(() => observer.desktop(desktop), 'the desktop in the arrangement');
    await driver.click({ key: `sidebar.desktop.${desktop}` });
    await observer.waitFor(() => observer.currentDesktopId() === desktop, 'the desktop current');
    await driver.waitFor({ key: 'launcher.path.field' });
  });
  runner.registerCleanup('close_created_sessions', async () => {
    const open = created.filter((id) => observer.getSession(id));
    for (const id of open) observer.unregisterSession(id);
    await observer.waitFor(() => open.every((id) => !observer.getSession(id)), 'the scenario\'s chats closed', 30_000);
  });

  for (const machine of ['home', 'outpost']) {
    const host = machine === 'outpost' ? studio().id : '';
    const where = machine === 'outpost' ? OUTPOST : 'this machine';
    for (const journey of JOURNEYS) {
      const label = `${journey.name}-${machine}`;
      const cwd = path.join(fs.realpathSync(runner.sessionDir), label);
      writeMockSigmaFixture(cwd, { runs: [runOn(journey.provider.id)] });
      let id;
      let pane;
      const chip = async () => (await inTree(`settings.route.chat.${id}`))?.value ?? '';

      await runner.step(`${label}_the_launcher_starts_a_sigma_chat`, async () => {
        await driver.run('session.new');
        await driver.waitFor({ key: 'launcher.path.field' });
        await driver.typeInto({ key: 'launcher.path.field' }, machine === 'outpost' ? `${OUTPOST}:${cwd}/` : `${cwd}/`);
        const letter = await named({ key: 'launcher.agent.sigma.keys' });
        runner.assert(letter, 'the launcher offers Sigma with an Alt key', letter);
        await driver.pressKey(`alt+${letter.toLowerCase()}`);
        const chosen = await inTree('launcher.agent.sigma');
        runner.assert(chosen?.states?.includes('checked'), 'its Alt key chooses Sigma', chosen);
        await shot(`${label}-launcher`);
        await driver.pressKey('Enter');
        const session = await observer.waitForSession({ directory: cwd, timeoutMs: 60_000 });
        id = session.id;
        created.push(id);
        runner.assert(session.agent === 'sigma', 'Enter starts a Sigma chat', session);
        runner.assert((session.host || '') === host, `the chat runs on ${where}`, session);
        const tile = await observer.waitFor(() => observer.desktop(desktop)?.panes.find((p) => p.session_id === id)?.pane_id, 'the chat\'s tile', 30_000);
        pane = (name) => `tile.${tile}.chat.${name}`;
      });

      if (journey.provider.status !== 'ready') {
        await runner.step(`${label}_the_new_chat_opens_the_picker_on_its_providers_setup`, async () => {
          await driver.waitFor({ key: SETUP }, { timeoutMs: 30_000 });
          runner.assert((await named(part('name'))) === journey.provider.name, 'the setup names the chat\'s provider', await named(part('name')));
          const step = journey.provider.status === 'signed_out' ? 'Sign in' : 'Download';
          await shot(`${label}-setup-opens`);
          await driver.pressKey('Escape');
          await driver.waitFor({ key: FILTER }, { gone: true });
          runner.assert((await chip()) === `${journey.provider.name} · ${step}`, `the chip reads ${step}`, await chip());
          await driver.pressKey('mod+shift+m');
          await driver.waitFor({ key: SETUP });
          if (journey.provider.status === 'not_installed') {
            runner.assert((await named(part('said'))) === `Not installed on ${where}`, 'the setup says the provider is missing on the chat\'s machine', await named(part('said')));
            await driver.waitFor(part('install'));
            await shot(`${label}-setup-download`);
            await driver.pressKey('Enter');
            await driver.waitFor({ ...part('said'), name: `Downloading to ${where}…` }, { timeoutMs: 30_000 });
            await driver.waitFor(part('cancel'));
            await shot(`${label}-downloading`);
            releaseMockSigmaInstall(sigmaHome[machine], journey.provider.id);
          }
          await driver.waitFor({ ...part('said'), name: `Not signed in on ${where}` }, { timeoutMs: 30_000 });
          await driver.waitFor(part('sign_in'));
          runner.assert(!(await driver.find({ key: `chat.${id}.${ANSWER}` })), 'nothing was sent while the provider was not ready');
          await shot(`${label}-setup-sign-in`);
        });

        await runner.step(`${label}_return_signs_in_in_a_terminal_on_the_chats_machine`, async () => {
          const before = new Set(observer.terminalBindings.keys());
          await driver.pressKey('Enter');
          const terminal = await observer.waitFor(() => [...observer.terminalBindings.keys()].find((t) => !before.has(t)), 'the sign-in shell', 30_000);
          await driver.waitFor({ key: `terminal.${terminal}` }, { timeoutMs: 30_000 });
          runner.assert((await named(part('machine'))) === where, 'the terminal\'s title bar names the chat\'s machine', await named(part('machine')));
          runner.assert((await named(part('command'))).includes('login'), 'the title bar names the sign-in command', await named(part('command')));
          await driver.state(`terminal:${terminal}`, { includes: 'login', timeoutMs: 30_000 });
          runner.assert(focusedKey(await driver.tree())?.startsWith('chat.sign_in.terminal'), 'the shell holds the keys', focusedKey(await driver.tree()));
          await shot(`${label}-sign-in-terminal`);
          await driver.pressKey('Enter');
          await driver.state(`terminal:${terminal}`, { includes: 'Paste the code', timeoutMs: 30_000 });
          await driver.typeInto(null, MOCK_SIGMA_SIGN_IN_CODE);
          await driver.pressKey('Enter');
          await driver.waitFor({ key: SETUP }, { gone: true, timeoutMs: 30_000 });
          await driver.waitFor({ key: `${PICKER}.model.0` }, { timeoutMs: 30_000 });
          const first = await inTree(`${PICKER}.model.0`);
          runner.assert(first.states?.includes('selected'), 'the picker lands on the provider\'s models with the first highlighted', first);
          await shot(`${label}-models`);
        });

        await runner.step(`${label}_return_picks_the_first_model`, async () => {
          await driver.pressKey('Enter');
          await driver.waitFor({ key: FILTER }, { gone: true });
          runner.assert(!(await chip()).includes('Sign in'), 'the chip no longer asks to sign in', await chip());
          runner.assert(focusedKey(await driver.tree()) === pane('composer'), 'the composer takes the keys back', focusedKey(await driver.tree()));
        });
      }

      await runner.step(`${label}_return_sends_the_first_prompt_and_the_answer_shows`, async () => {
        await driver.waitFor({ key: pane('status'), name: 'Ready' }, { timeoutMs: 30_000 });
        runner.assert(!(await driver.find({ key: SETUP })), 'a ready provider needs no setup');
        await type(PROMPT);
        runner.assert(focusedKey(await driver.tree()) === pane('composer'), 'typing in the chat writes in its composer', focusedKey(await driver.tree()));
        await shot(`${label}-first-prompt`);
        await driver.pressKey('Enter');
        await driver.waitFor({ key: `chat.${id}.${ANSWER}` }, { timeoutMs: 30_000 });
        await driver.waitFor({ key: pane('status'), name: 'Ready' }, { timeoutMs: 30_000 });
        const composed = nodes(await driver.tree()).find((node) => node.key === pane('composer'))?.value;
        runner.assert(!composed, 'the words left the composer as they were sent', composed);
        await driver.atRest();
        await shot(`${label}-answer`);
      });

      await runner.step(`${label}_closing_the_chat_brings_the_launcher_back`, async () => {
        observer.unregisterSession(id);
        await observer.waitFor(() => !observer.getSession(id), 'the chat closed', 30_000);
        created.splice(created.indexOf(id), 1);
        await driver.waitFor({ key: 'launcher.path.field' }, { timeoutMs: 30_000 });
      });
    }
  }

  await runner.finishSuccess({ desktopId: desktop });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
