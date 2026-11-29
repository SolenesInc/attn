#!/usr/bin/env node

import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const options = parseCommonArgs(process.argv.slice(2));
const runner = createScenarioRunner(options, {
  scenarioId: 'NATIVE-LAUNCHER-ONE-SPAWN', tier: 'tier1-local-shell', prefix: 'native-launcher-one-spawn', allowRealAgents: false,
  metadata: { focus: 'With launch tiles on, Launcher 2.0 on an empty desktop picks a repository, names a new worktree and starts a terminal there with one spawn: it closes at Enter, and the session\'s tile becomes the terminal in the new worktree. An agent the launcher starts in a new worktree is named after the worktree, so its first prompt can title it' },
});
const client = new UiAutomationClient({ appPath: options.appPath });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
const shot = (name) => driver.screenshot(path.join(runner.runDir, `${name}.png`));
runner.registerFailureEvidence('failure-native.png', () => driver.screenshot(path.join(runner.runDir, 'failure-native.png')));
runner.registerFailureEvidence('failure-tree.json', async () => runner.writeJson('failure-tree.json', await driver.tree()));
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('quit_app', () => client.quitApp());

function repository() {
  const dir = path.join(runner.sessionDir, 'shop');
  fs.mkdirSync(dir, { recursive: true });
  const git = (...args) => execFileSync('git', ['-C', dir, ...args], { stdio: 'ignore' });
  git('init', '-q', '-b', 'main');
  git('-c', 'user.email=scenario@attn.invalid', '-c', 'user.name=Scenario', 'commit', '-q', '--allow-empty', '-m', 'seed');
  return fs.realpathSync(dir);
}

try {
  await runner.step('launch_app', async () => {
    await launchFreshAppAndConnect(client, observer);
    await driver.setWindowBounds({ x: 0, y: 0, width: 1600, height: 1000 });
    for (const [key, value] of [['new_session_launcher_enabled', 'true'], ['launch_tile_enabled', 'true'], ['queue_mode_enabled', 'false']]) {
      queueDaemonSettingRestore(observer, key);
      observer.send({ cmd: 'set_setting', key, value });
      await observer.waitFor(() => observer.getSetting(key) === value, `${key} is ${value}`);
    }
  });

  let desktop;
  await runner.step('an_empty_desktop_shows_the_launcher', async () => {
    const before = observer.currentDesktopId();
    desktop = await observer.createDesktop();
    runner.registerCleanup('close_scenario_desktop', () => observer.closeDesktop(desktop.id));
    if (before) runner.registerCleanup('restore_current_desktop', () => observer.returnToDesktop(before));
    await driver.click({ key: `sidebar.desktop.${desktop.id}` });
    await driver.waitFor({ key: 'launcher.path.field' });
  });

  const repo = repository();
  const branch = `one-spawn-${crypto.randomBytes(3).toString('hex')}`;
  const worktree = path.join(path.dirname(repo), `shop--${branch}`);
  runner.registerCleanup('delete_worktree', async () => {
    if (!fs.existsSync(worktree)) return;
    await observer.requestResult({ cmd: 'delete_worktree', path: worktree, force: true, request_id: crypto.randomUUID() }, 'delete_worktree_result');
  });

  let session;
  await runner.step('enter_on_a_new_worktree_closes_the_launcher_at_once', async () => {
    await driver.run('session.new');
    await driver.typeInto({ key: 'launcher.path.field' }, repo);
    await driver.pressKey('Tab');
    await driver.waitFor({ role: 'list-box', name: 'Where' });
    await driver.typeInto({ key: 'launcher.path.field' }, branch);
    await driver.waitFor({ key: 'launcher.where.row.0' });
    await shot('00-where');
    await driver.pressKey('mod+Enter');
    runner.assert((await driver.find({ key: 'launcher.path.field' })) == null, 'the launcher is gone in the frame that handled Enter');
    await shot('01-after-enter');
    session = await observer.waitForSession({ directory: worktree, timeoutMs: 30_000 });
    runner.registerCleanup('close_session', () => observer.unregisterSession(session.id));
    runner.assert(session.agent === 'shell', 'the launch starts a terminal', session);
  });

  await runner.step('the_tile_becomes_the_terminal_in_the_new_worktree', async () => {
    const pane = await observer.waitForTerminalPane(session.id, 30_000);
    runner.assert(observer.desktopOf(session.id)?.id === desktop.id, 'the session lands on the launcher\'s desktop', observer.describeArrangement());
    await driver.waitFor({ key: `launch.${session.id}` }, { gone: true });
    const runtime = pane.runtime_id;
    await driver.waitFor({ key: `terminal.${runtime}` });
    await driver.typeInto(null, 'printf "IN_%s\\n" "$(git branch --show-current)"');
    await driver.pressKey('Enter');
    await driver.state(`terminal:${runtime}`, { includes: `IN_${branch}`, timeoutMs: 30_000 });
    await shot('02-terminal');
  });

  await runner.step('an_agent_in_a_new_worktree_is_named_after_the_worktree', async () => {
    queueDaemonSettingRestore(observer, 'new_session_agent');
    observer.send({ cmd: 'set_setting', key: 'new_session_agent', value: 'claude' });
    await observer.waitFor(() => observer.getSetting('new_session_agent') === 'claude', 'new_session_agent is claude');
    const named = `named-${crypto.randomBytes(3).toString('hex')}`;
    const agentWorktree = path.join(path.dirname(repo), `shop--${named}`);
    runner.registerCleanup('delete_agent_worktree', async () => {
      if (!fs.existsSync(agentWorktree)) return;
      await observer.requestResult({ cmd: 'delete_worktree', path: agentWorktree, force: true, request_id: crypto.randomUUID() }, 'delete_worktree_result');
    });
    await driver.run('session.new');
    await driver.typeInto({ key: 'new-session.path.field' }, repo);
    await driver.pressKey('Tab');
    await driver.waitFor({ role: 'list-box', name: 'Where' });
    await driver.typeInto({ key: 'new-session.path.field' }, named);
    await driver.waitFor({ key: 'new-session.where.row.0' });
    await driver.pressKey('Enter');
    const agent = await observer.waitForSession({ directory: agentWorktree, timeoutMs: 30_000 });
    runner.registerCleanup('close_agent_session', () => observer.unregisterSession(agent.id));
    runner.assert(agent.agent === 'claude', 'Enter starts the chosen harness', agent);
    runner.assert(agent.label === `shop--${named}`, 'the agent is named after its worktree, not the repository', agent);
    await shot('03-agent');
  });

  await runner.finishSuccess({ desktopId: desktop.id, session: session.id, worktree });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
