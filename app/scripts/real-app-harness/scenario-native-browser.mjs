#!/usr/bin/env node

import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { PNG } from 'pngjs';
import { launchFreshAppAndConnect, parseCommonArgs, queueDaemonSettingRestore, writeDaemonSettings } from './common.mjs';
import { DaemonObserver } from './daemonObserver.mjs';
import { currentHarnessInstance, instanceCliEnv } from './harnessInstance.mjs';
import { appCliInTree, createWindowDriver } from './platform.mjs';
import { createScenarioRunner } from './scenarioRunner.mjs';
import { UiAutomationClient } from './uiAutomationClient.mjs';

const TILE = 'tile-browser';
const exec = promisify(execFile);
const KEY_CODE_RIGHT_BRACKET = '30';
const PAGE_AFTER_OPEN_MS = 500; // The first wait after open, cli.json ms on an M-series Mac over 10 runs: Chromium 32-34 ms and WebKit 50-67 ms with open answering once the page exists, 111-160 ms before.
const QUIT_TRIPWIRE_MS = 10_000; // quitApp's limit; a quit with Chromium running ended in under 1 s on macvm.
const LOG_OUT_QUIT_MS = 2_000;
const chromium = process.argv.includes('--chromium');
const options = parseCommonArgs(process.argv.slice(2).filter((arg) => arg !== '--chromium'));
const runner = createScenarioRunner(options, {
  scenarioId: chromium ? 'NATIVE-BROWSER-CHROMIUM' : 'NATIVE-BROWSER', tier: 'tier1-local-shell', prefix: chromium ? 'native-browser-chromium' : 'native-browser',
  metadata: { focus: 'In the native app an agent opens a browser tile, waits, reads, types, clicks, follows history, answers a dialog, captures a screenshot and a PDF, reads cookies, and the close key closes the tile, without the app taking focus' },
});
const client = new UiAutomationClient({ appPath: options.appPath });
const observer = new DaemonObserver({ wsUrl: options.wsUrl });
const driver = createWindowDriver({ appPath: options.appPath, client });
const receipts = [];

const pages = {
  blank: '<title>blank</title><a id="blank" href="/other" target="_blank" >Other</a>',
  leaving: '<title>leaving</title><a id="go" href="/other">Go</a><script>addEventListener("beforeunload", (event) => event.preventDefault())</script>',
  page: '<title>page</title><h1 id="page">page</h1><input id="field" aria-label="Field" autofocus><input id="when" type="date"><button id="go" onclick="document.querySelector(\'h1\').textContent=\'Clicked \'+document.querySelector(\'input\').value">Go</button><button id="ask" onclick="document.querySelector(\'h1\').textContent=\'Asked \'+prompt(\'Your name?\',\'Ada\')">Ask</button><a id="next" href="/other">Other</a><script>document.cookie="drive=1; path=/"</script>',
  other: '<title>other</title><h1 id="other">Other heading</h1><input id="kept" autofocus oninput="if (this.value === \'kept\') document.querySelector(\'h1\').textContent=\'Typed kept\'">',
  chat: '<title>chat</title><h1 id="chat"></h1><script>document.querySelector("h1").textContent = "Chat " + location.hash</script>',
  files: '<title>files</title><h1 id="files">files</h1><a id="file" href="/file">File</a><a id="file-in-a-tab" href="/file" target="_blank">File in a tab</a>',
  popped: '<title>popped</title><h1 id="popped">popped</h1>',
  unpainted: '<title>unpainted</title><link rel="stylesheet" href="/held.css"><h1 id="unpainted">unpainted</h1>',
  'popup-frame': '<script>const click = () => { const a = document.createElement("a"); a.href = "/popped"; a.target = "_blank"; a.click() }; click(); parent.postMessage("tried", "*"); addEventListener("message", (event) => { if (event.data === "link") click(); else window.open("/popped"); parent.postMessage(event.data, "*") })</script>',
};
pages.fading = `<title>fading</title><style>body{margin:0;background:rgb(200,0,0)}div{position:fixed;top:0;bottom:0;width:50%;opacity:0;background:rgb(0,0,200)}#styled{left:0;transition:opacity .25s}#scripted{right:0}</style><div id="styled"></div><div id="scripted"></div><script>addEventListener('cover', () => { document.querySelector('#styled').style.opacity = 1; let began; requestAnimationFrame(function step(now) { began ??= now; const share = Math.min(1, (now - began) / 250); document.querySelector('#scripted').style.opacity = share; if (share < 1) requestAnimationFrame(step); }); })</script>`;
const framed = (port) => `<title>framed</title><a id="blank" href="/other" target="_blank">Other</a><button id="press-link" onclick="document.querySelector('iframe').contentWindow.postMessage('link', '*')">Press the frame for its link</button><button id="press-window" onclick="document.querySelector('iframe').contentWindow.postMessage('window', '*')">Press the frame for a window</button><iframe sandbox="allow-scripts allow-popups" src="http://localhost:${port}/popup-frame"></iframe><script>addEventListener("message", (event) => document.body.insertAdjacentHTML("beforeend", "<p id=" + event.data + ">" + event.data + "</p>"))</script>`;
const KEPT_TAKES_KEYS = 'const done = arguments[arguments.length - 1]; const ready = () => document.hasFocus() && document.activeElement?.id === "kept"; if (ready()) return done(true); addEventListener("focus", function check() { if (ready()) { removeEventListener("focus", check, true); done(true); } }, true)';
const TYPING_STATE = 'const kept = document.querySelector("#kept"); return { hasFocus: document.hasFocus(), active: document.activeElement?.id || document.activeElement?.tagName || null, kept: kept?.value ?? null, heading: document.querySelector("h1")?.textContent ?? null, visibility: document.visibilityState }';
const requested = [];
const savedName = `attn-scenario-${crypto.randomUUID()}`;
let heldStylesheetAsked;
const heldStylesheet = new Promise((resolve) => { heldStylesheetAsked = resolve; });
const server = http.createServer((request, response) => {
  requested.push(request.url);
  if (request.url === '/held.css') return heldStylesheetAsked(response);
  if (request.url === '/file') {
    response.setHeader('content-disposition', `attachment; filename="${savedName}.html"`);
    return response.end('<title>saved</title>');
  }
  response.setHeader('content-type', 'text/html');
  const page = request.url.slice(1);
  response.end((page === 'framed' ? framed(server.address().port) : pages[page]) ?? '<title>missing</title>');
});

const cli = async (...args) => {
  const began = Date.now();
  try {
    const result = await exec(appCliInTree(options.appPath), args, { env: instanceCliEnv(currentHarnessInstance()), cwd: runner.sessionDir });
    receipts.push({ args, ms: Date.now() - began, ...result });
    return result.stdout;
  } catch (error) {
    receipts.push({ args, ms: Date.now() - began, stdout: error.stdout, stderr: error.stderr, code: error.code });
    throw error;
  } finally {
    runner.writeJson('cli.json', receipts);
  }
};

async function codeSignClones() {
  const temporary = (await exec('getconf', ['DARWIN_USER_TEMP_DIR'])).stdout.trim();
  const clones = path.join(temporary, '..', 'X', `${client.bundleId}.code_sign_clone`);
  return fs.existsSync(clones) ? fs.readdirSync(clones) : [];
}

const QUIT_FOR_LOG_OUT = `ObjC.import('AppKit');
function run([bundleId]) {
  const code = (text) => [...text].reduce((sum, letter) => sum * 256 + letter.charCodeAt(0), 0);
  const { processIdentifier } = $.NSRunningApplication.runningApplicationsWithBundleIdentifier(bundleId).objectAtIndex(0);
  const app = $.NSAppleEventDescriptor.descriptorWithProcessIdentifier(processIdentifier);
  const quit = $.NSAppleEventDescriptor.appleEventWithEventClassEventIDTargetDescriptorReturnIDTransactionID(code('aevt'), code('quit'), app, -1, 0);
  quit.setAttributeDescriptorForKeyword($.NSAppleEventDescriptor.descriptorWithEnumCode(code('rlgo')), code('why?'));
  quit.sendEventWithOptionsTimeoutError($.NSAppleEventSendNoReply, 5, null);
}`;

async function assertQuits(exited, limitMs) {
  const ended = await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, limitMs, false).unref())]);
  runner.assert(ended, 'the app process exits', { limitMs });
  runner.assert(ended.signal == null, 'the app quits instead of crashing', ended);
}

function leafOf(desktop, leafId) {
  const walk = (node) => {
    if (!node) return null;
    if (node.pane_id === leafId || node.tile_id === leafId) return node;
    for (const child of node.children ?? []) {
      const found = walk(child);
      if (found) return found;
    }
    return null;
  };
  return walk(JSON.parse(desktop?.tree_json || 'null'));
}

runner.registerCleanup('close_page_server', () => { server.closeAllConnections(); return new Promise((resolve) => server.close(resolve)); });
runner.registerCleanup('close_observer', () => observer.close());
runner.registerCleanup('quit_app', () => client.quitApp());

try {
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const at = (page) => `http://127.0.0.1:${server.address().port}/${page}`;
  const frontmostBefore = await driver.frontmostBundleId();
  const clonesBefore = chromium ? await codeSignClones() : [];
  await runner.step('launch_app', () => launchFreshAppAndConnect(client, observer));
  if (chromium) {
    await runner.step('relaunch_with_browser_tiles_on_chromium', async () => {
      const on = ['browser_chromium_enabled', 'browser_restart_enabled'];
      for (const key of on) queueDaemonSettingRestore(observer, key);
      await writeDaemonSettings(on.map((key) => ({ key, value: 'true' })), { wsUrl: options.wsUrl });
      await client.launchFreshApp();
      await client.waitForReady(20_000);
    });
  }
  await runner.step('widen_the_window_for_two_tiles', () => driver.widenWindow(1600));

  let desktop;
  await runner.step('make_a_desktop', async () => {
    const before = observer.currentDesktopId();
    desktop = await observer.createDesktop();
    runner.registerCleanup('close_desktop', () => observer.closeDesktop(desktop.id));
    if (before) runner.registerCleanup('restore_current_desktop', () => observer.returnToDesktop(before));
    await driver.click({ key: `sidebar.desktop.${desktop.id}` });
    await driver.waitFor({ key: 'launcher.path.field' });
  });

  let shell;
  await runner.step('a_shell_to_open_the_browser_beside', async () => {
    const id = crypto.randomUUID();
    const cwd = path.join(runner.sessionDir, 'shell');
    fs.mkdirSync(cwd, { recursive: true });
    const spawned = observer.waitForMessage((message) => message.event === 'spawn_result' && message.id === id && message, 'shell spawned');
    observer.send({ cmd: 'spawn_session', id, agent: 'shell', cwd, profile_id: observer.profileId, placement: { desktop_id: desktop.id }, label: 'shell', cols: 80, rows: 24 });
    const result = await spawned;
    runner.assert(result.success && result.pane_id, 'spawn_session starts the shell', result);
    runner.registerCleanup('unregister_shell', () => observer.unregisterSession(id));
    shell = { id, pane: result.pane_id };
  });

  const browser = (...args) => cli('browser', ...args, '--session', shell.id);
  const snapshot = async () => JSON.parse(await browser('snapshot'));
  const waitFor = (css) => browser('wait', '--using', 'css', '--value', css, '--state', 'visible');
  const waitText = (text) => browser('wait', '--using', 'text', '--value', text, '--state', 'visible');

  await runner.step('an_agent_opens_a_page_and_the_tile_shows_it', async () => {
    const opened = await browser('open', at('page'));
    runner.assert(opened.includes(`opened ${at('page')}`), 'open reports the address', opened);
    await browser('wait', '--using', 'css', '--value', '#page', '--state', 'visible', '--timeout', String(PAGE_AFTER_OPEN_MS));
    await driver.waitFor({ key: `tile.${TILE}.page.${desktop.id}` });
    const read = await snapshot();
    runner.assert(read.title === 'page', 'the snapshot reads the page the tile shows', read);
    const engine = await browser('command', 'execute_script', '--params', JSON.stringify({ script: 'return navigator.userAgent', args: [] }));
    runner.assert(engine.includes('Chrome/') === chromium, 'the tile runs on the engine this run is for', engine);
    const stored = leafOf(observer.desktop(desktop.id), TILE);
    runner.assert(stored?.tile_params === at('page'), 'the tile stores the address', stored);
    await driver.atRest();
    const windowAfterOpen = await driver.state('window');
    runner.assert(observer.desktop(desktop.id)?.active_pane_id === shell.pane, 'opening an autofocus page keeps the shell active', { active: observer.desktop(desktop.id)?.active_pane_id, shell: shell.pane });
    runner.assert(windowAfterOpen?.keyboard?.pane === shell.pane, 'opening an autofocus page keeps the keyboard on the shell', windowAfterOpen);
  });

  await runner.step('type_click_and_wait', async () => {
    const typed = JSON.parse(await browser('type', '--selector', '#field', '--text', 'drive'));
    const activeEl = JSON.parse(await browser('command', 'get_active_element'));
    runner.assert(
      activeEl['element-6066-11e4-a52e-4f735466cecf'] === typed.element?.['element-6066-11e4-a52e-4f735466cecf'],
      'typing still focuses the DOM input inside the page',
      { typed, activeEl },
    );
    await browser('click', '--selector', '#go');
    await waitText('Clicked drive');
    await browser('type', '--selector', '#when', '--text', '2026-12-17');
    const when = await browser('command', 'execute_script', '--params', JSON.stringify({ script: 'return document.querySelector("#when").value', args: [] }));
    runner.assert(when.includes('2026-12-17'), 'typing a date sets that date', when);
    await driver.atRest();
    const windowAfterDrive = await driver.state('window');
    runner.assert(observer.desktop(desktop.id)?.active_pane_id === shell.pane, 'typing and clicking in the browser keeps the shell active', { active: observer.desktop(desktop.id)?.active_pane_id, shell: shell.pane });
    runner.assert(windowAfterDrive?.keyboard?.pane === shell.pane, 'typing and clicking in the browser keeps the keyboard on the shell', windowAfterDrive);
  });

  await runner.step('a_dialog_during_an_action_is_the_agents', async () => {
    const clicked = await browser('click', '--selector', '#ask');
    runner.assert(clicked.trim() === 'null' || clicked.trim() === '', 'the dialog ends the click', clicked);
    const text = await browser('command', 'get_alert_text');
    runner.assert(text.includes('Your name?'), 'the agent reads the dialog', text);
    await browser('command', 'send_alert_text', '--params', JSON.stringify({ text: 'Grace' }));
    await browser('command', 'accept_alert');
    await waitText('Asked Grace');
  });

  await runner.step('a_page_that_asks_to_stay_is_left_without_a_dialog', async () => {
    await browser('open', at('leaving'));
    await waitFor('#go');
    await browser('click', '--selector', '#go');
    await waitText('Other heading');
    await browser('open', at('page'));
    await waitFor('#page');
  });

  await runner.step('history_moves_the_page_and_the_stored_address', async () => {
    await browser('click', '--selector', '#next');
    await waitText('Other heading');
    await observer.waitFor(() => leafOf(observer.desktop(desktop.id), TILE)?.tile_params === at('other'), 'the tile stores where the page went');
    await browser('back');
    await waitFor('#page');
    await browser('reload');
    await waitFor('#page');
  });

  await runner.step('captures_and_cookies', async () => {
    const shot = path.join(runner.sessionDir, 'shot.png');
    const pdf = path.join(runner.sessionDir, 'page.pdf');
    await browser('screenshot', shot);
    await browser('pdf', pdf);
    runner.assert(fs.readFileSync(shot).subarray(1, 4).toString() === 'PNG', 'the screenshot is a PNG', { shot });
    runner.assert(fs.readFileSync(pdf).subarray(0, 4).toString() === '%PDF', 'the PDF is a PDF', { pdf });
    const cookies = JSON.parse(await browser('cookies'));
    runner.assert(cookies.some((cookie) => cookie.name === 'drive' && cookie.value === '1'), 'the page\'s cookie reads back', cookies);
  });

  await runner.step('a_capture_of_a_page_on_another_desktop_shows_what_faded_in_there', async () => {
    const run = (script) => browser('command', 'execute_script', '--params', JSON.stringify({ script, args: [] }));
    await browser('open', at('fading'));
    await browser('wait', '--using', 'css', '--value', '#scripted', '--state', 'attached');
    const elsewhere = await observer.createDesktop();
    runner.registerCleanup('close_other_desktop', () => observer.closeDesktop(elsewhere.id));
    for (const verb of ['screenshot', 'pdf']) {
      await driver.click({ key: `sidebar.desktop.${desktop.id}` });
      await browser('reload');
      await browser('wait', '--using', 'css', '--value', '#scripted', '--state', 'attached');
      await driver.waitFor({ key: `tile.${TILE}.page.${desktop.id}` });
      await driver.atRest();
      await driver.click({ key: `sidebar.desktop.${elsewhere.id}` });
      await driver.waitFor({ key: `tile.${TILE}.page.${desktop.id}` }, { gone: true });
      await run('return document.visibilityState === "hidden" || new Promise((hidden) => document.addEventListener("visibilitychange", () => hidden(true), { once: true }))');
      const visibility = await run('dispatchEvent(new Event("cover")); return document.visibilityState');
      runner.assert(visibility.includes('hidden'), 'the page is hidden when it changes', visibility);
      const captured = path.join(runner.sessionDir, `faded-in.${verb === 'pdf' ? 'pdf' : 'png'}`);
      await browser(verb, captured);
      const picture = verb === 'pdf' ? `${captured}.png` : captured;
      if (verb === 'pdf') await exec('sips', ['-s', 'format', 'png', captured, '--out', picture]);
      const image = PNG.sync.read(fs.readFileSync(picture));
      const colors = [0.25, 0.75].map((share) => {
        const pixel = (Math.floor(image.height / 2) * image.width + Math.floor(image.width * share)) * 4;
        return [...image.data.subarray(pixel, pixel + 3)];
      });
      runner.assert(colors.every(([red, , blue]) => blue > 150 && red < 80), `the ${verb} shows both faded-in halves`, { colors });
    }
    await driver.click({ key: `sidebar.desktop.${desktop.id}` });
    await browser('open', at('page'));
    await waitFor('#page');
  });

  const tabs = () => leafOf(observer.desktop(desktop.id), TILE)?.tabs ?? [];

  const colorAtPageCenter = async (name) => {
    const { rect: [x, y, w, h] } = await driver.waitFor({ key: `tile.${TILE}.page.${desktop.id}` });
    const file = path.join(runner.runDir, `${name}.png`);
    await driver.screenshot(file);
    const image = PNG.sync.read(fs.readFileSync(file));
    const scale = image.width / (await driver.find({ key: 'window' })).rect[2];
    const center = (Math.round((y + h / 2) * scale) * image.width + Math.round((x + w / 2) * scale)) * 4;
    return [...image.data.subarray(center, center + 3)];
  };
  const white = (color) => color.every((channel) => channel >= 250);

  await runner.step('an_empty_tab_shows_attns_background_while_the_agent_works_behind_it', async () => {
    const address = { key: `tile.${TILE}.address.${desktop.id}` };
    const strip = (index) => ({ key: `tile.${TILE}.tabs.${desktop.id}.${index}` });
    const stored = () => leafOf(observer.desktop(desktop.id), TILE);
    await driver.click({ key: `tile.${TILE}.page.${desktop.id}` });
    await observer.waitFor(() => observer.desktop(desktop.id)?.active_pane_id === TILE, 'the browser tile is active');
    await driver.pressKey(process.platform === 'darwin' ? 'mod+t' : 'mod+shift+t');
    await driver.waitFor(strip(1));
    await driver.atRest();
    const color = await colorAtPageCenter('empty-tab');
    runner.assert(!white(color), 'the empty tab shows no white', { color });
    runner.assert(!(await driver.find(address)).value, 'the address field is empty', await driver.find(address));
    runner.assert(stored().tile_params === at('page') && tabs().length === 0, 'the tile stores only its web tab', stored());
    runner.assert((await snapshot()).title === 'page', 'the agent reads the web tab behind the empty one');
    await browser('open', at('other'));
    await waitText('Other heading');
    await browser('screenshot', path.join(runner.sessionDir, 'behind-the-empty-tab.png'));
    await driver.atRest();
    runner.assert(!white(await colorAtPageCenter('empty-tab-after-open')), 'the agent\'s open leaves the empty tab shown', stored());
    await driver.typeInto(address, at('page'));
    await driver.pressKey('Enter');
    await observer.waitFor(() => tabs().length === 2 && stored().tile_params === at('page'), 'the typed address loads in the new tab');
    await waitFor('#page');
    runner.assert(white(await colorAtPageCenter('new-tab-loaded')), 'the page shows in the new tab', stored());
    await driver.click({ key: `tile.${TILE}.new-tab` });
    await driver.waitFor(strip(2));
    await driver.pressKey(process.platform === 'darwin' ? 'mod+w' : 'mod+shift+w');
    await driver.waitFor(strip(2), { gone: true });
    runner.assert(tabs().length === 2, 'closing the empty tab leaves the web tabs', stored());
    await driver.click(strip(0));
    await observer.waitFor(() => stored().tile_params === at('other'), 'the first tab shows');
    await driver.click({ key: `tile.${TILE}.page.${desktop.id}` });
    await driver.pressKey(process.platform === 'darwin' ? 'mod+w' : 'mod+shift+w');
    await observer.waitFor(() => tabs().length === 0 && stored().tile_params === at('page'), 'one tab is left');
    await waitFor('#page');
  });

  await runner.step('a_pinned_tab_keeps_its_page_and_one_other_tab_takes_what_opens', async () => {
    const strip = (index, part = '') => ({ key: `tile.${TILE}.tabs.${desktop.id}.${index}${part}` });
    const stored = () => leafOf(observer.desktop(desktop.id), TILE);
    const holds = (urls, shown, message) => observer.waitFor(() => JSON.stringify(tabs().map((tab) => [tab.url, tab.pinned === true])) === JSON.stringify(urls) && (stored().tab_shown ?? 0) === shown, message);
    const pinned = [at('page'), true];
    await browser('type', '--selector', '#field', '--text', 'draft');
    await driver.click({ key: `tile.${TILE}.pin-tab` });
    await holds([pinned], 0, 'the only tab is stored pinned');

    await browser('open', at('other'));
    await waitText('Other heading');
    await holds([pinned, [at('other'), false]], 1, 'the page opens in a second tab');
    await driver.click(strip(0));
    await holds([pinned, [at('other'), false]], 0, 'the pinned tab shows again');
    await browser('open', at('chat#one'));
    await waitText('Chat #one');
    await holds([pinned, [at('chat#one'), false]], 1, 'the next page takes the same second tab');

    await driver.click(strip(0));
    await holds([pinned, [at('chat#one'), false]], 0, 'the pinned tab shows before the hash moves');
    await browser('click', '--selector', '#go');
    await waitText('Clicked draft');
    await browser('open', at('chat#two'));
    await browser('reload');
    await waitText('Chat #two');
    await holds([pinned, [at('chat#two'), false]], 1, 'a reload after the open acts on the opened page');

    await driver.pressKey(process.platform === 'darwin' ? 'mod+w' : 'mod+shift+w');
    await holds([pinned], 0, 'the close key closes the second tab');
    const field = await browser('find', '--using', 'css', '--value', '#field');
    const element = JSON.parse(field)['element-6066-11e4-a52e-4f735466cecf'];
    const draft = await browser('command', 'get_element_property', '--params', JSON.stringify({ element, name: 'value' }));
    runner.assert(draft.includes('draft'), 'the pinned page kept what was typed in it', draft);
    await browser('type', '--element', element, '--text', 'typed by an agent');
    const typed = await browser('command', 'get_element_property', '--params', JSON.stringify({ element, name: 'value' }));
    runner.assert(typed.includes('typed by an agent'), 'an agent types in the pinned page', typed);
    const refused = await browser('back').then(() => '', (error) => `${error.stderr ?? error}`);
    runner.assert(refused.includes('the browser tab is pinned'), 'an agent cannot take the pinned page back', refused);
    await driver.click({ key: `tile.${TILE}.page.${desktop.id}` });
    await driver.pressKey(process.platform === 'darwin' ? 'mod+w' : 'mod+shift+w');
    await driver.waitFor({ key: 'notice.text' });
    const { notice } = await driver.state('window');
    runner.assert(notice?.includes('pinned') && tabs().length === 1, 'the close key leaves the pinned tab and says why', { notice, tabs: tabs() });

    const nameField = { key: `tile.${TILE}.name.${desktop.id}` };
    await driver.doubleClick(strip(0));
    await driver.typeInto(nameField, '📬');
    await driver.pressKey('enter');
    await observer.waitFor(() => tabs()[0]?.name === '📬', 'the new name is stored');
    await driver.waitFor({ ...strip(0), name: '📬' });
    await driver.doubleClick(strip(0));
    await driver.waitFor(nameField);
    await driver.pressKey('backspace');
    await driver.pressKey('enter');
    await observer.waitFor(() => tabs().length === 1 && !tabs()[0].name, 'an empty name brings the title back');

    await driver.click(strip(0, '.pin'));
    await observer.waitFor(() => tabs().length === 0 && stored().tile_params === at('page'), 'unpinning leaves one plain tab');
    await driver.waitFor(strip(0), { gone: true });
  });

  await runner.step('a_starred_page_opens_from_the_favorites_bar', async () => {
    queueDaemonSettingRestore(observer, 'browser.favorites');
    const favorite = (part = '') => ({ key: `tile.${TILE}.favorites.${desktop.id}.0${part}` });
    const favorites = () => JSON.parse(observer.getSetting('browser.favorites') || '[]').map(({ url }) => url);
    await driver.click({ key: `tile.${TILE}.favorite` });
    await observer.waitFor(() => favorites().join() === at('page'), 'the star stores the page as a favorite');
    await driver.waitFor(favorite());
    await browser('open', at('other'));
    await waitText('Other heading');
    await driver.click(favorite());
    await observer.waitFor(() => leafOf(observer.desktop(desktop.id), TILE).tile_params === at('page') && tabs().length === 0, 'the favorite opens in the shown tab');
    await driver.click(favorite('.remove'));
    await observer.waitFor(() => favorites().length === 0, 'the bar removes the favorite');
    await driver.waitFor(favorite(), { gone: true });
  });

  if (chromium) {
    await runner.step('a_new_window_link_the_agent_clicks_opens_a_tab_in_the_tile', async () => {
      await browser('open', at('blank'));
      await waitFor('#blank');
      await browser('click', '--selector', '#blank');
      await waitText('Other heading');
      await observer.waitFor(() => tabs().length === 2 && leafOf(observer.desktop(desktop.id), TILE).tile_params === at('other'), 'the link opens a tab the tile shows');
    });
  } else {
    await runner.step('a_frame_never_replaces_the_page_and_opens_a_tab_behind_it_once_pressed', async () => {
      await browser('open', at('framed'));
      await waitFor('#tried');
      const read = await snapshot();
      runner.assert(read.title === 'framed' && !requested.includes('/popped') && tabs().length === 0, 'the sandboxed frame\'s scripted click opens nothing without a press', { read, requested, tabs: tabs() });
      for (const [asked, count] of [['link', 2], ['window', 3]]) {
        await browser('click', '--selector', `#press-${asked}`);
        await waitFor(`#${asked}`);
        await observer.waitFor(() => tabs().length === count, `the frame's ${asked} opens a tab`);
        const behind = await snapshot();
        const stored = leafOf(observer.desktop(desktop.id), TILE);
        runner.assert(behind.title === 'framed' && stored.tile_params === at('framed') && tabs().at(-1).url === `http://localhost:${server.address().port}/popped`, `the frame's ${asked} leaves the page shown, with the new tab behind it`, { behind, stored });
      }
      await browser('click', '--selector', '#blank');
      await waitText('Other heading');
      runner.assert(tabs().length === 3, 'the page\'s own link loads in the shown tab', { tabs: tabs() });
    });
  }

  await runner.step('the_close_key_on_the_browser_tile_closes_it', async () => {
    await driver.click({ key: `tile.${TILE}.page.${desktop.id}` });
    await observer.waitFor(() => observer.desktop(desktop.id)?.active_pane_id === TILE, 'the browser tile is active');
    const close = () => driver.pressKey(process.platform === 'darwin' ? 'mod+w' : 'mod+shift+w');
    for (const left of chromium ? [0] : [2, 0]) {
      await close();
      await observer.waitFor(() => tabs().length === left, 'the close key closes the shown tab first');
    }
    await close();
    await observer.waitFor(() => !leafOf(observer.desktop(desktop.id), TILE), 'the browser tile closed');
    runner.assert(leafOf(observer.desktop(desktop.id), shell.pane), 'the shell beside it stays');
    await driver.waitFor({ key: `tile.${TILE}` }, { gone: true });
  });

  await runner.step('a_new_tile_shows_attns_background_until_its_page_paints', async () => {
    const opening = browser('open', at('unpainted'));
    const stylesheet = await heldStylesheet;
    const before = await colorAtPageCenter('page-before-its-paint');
    stylesheet.setHeader('content-type', 'text/css');
    stylesheet.end('');
    await opening;
    await waitFor('#unpainted');
    await browser('screenshot', path.join(runner.sessionDir, 'drawn-in-the-tile.png'));
    const after = await colorAtPageCenter('page-after-its-paint');
    runner.assert(!white(before), 'the tile is not white while its page has painted nothing', { before });
    runner.assert(white(after), 'a page with no background is white once painted', { after });
    await driver.click({ key: `tile.${TILE}.page.${desktop.id}` });
    await observer.waitFor(() => observer.desktop(desktop.id)?.active_pane_id === TILE, 'the browser tile is active');
    await driver.pressKey(process.platform === 'darwin' ? 'mod+w' : 'mod+shift+w');
    await observer.waitFor(() => !leafOf(observer.desktop(desktop.id), TILE), 'the browser tile closed');
  });

  const frontmostAfter = await driver.frontmostBundleId();
  runner.assert(frontmostAfter === frontmostBefore, 'the app took no focus', { frontmostBefore, frontmostAfter });

  if (chromium) {
    await runner.step('an_agent_navigating_in_the_frontmost_app_leaves_the_keyboard_on_the_shell', async () => {
      await driver.window.activateApp();
      await driver.window.runInputDriver(['wait_frontmost']);
      await browser('open', at('page'));
      await waitFor('#page');
      await browser('open', at('blank'));
      await waitFor('#blank');
      await driver.atRest();
      const windowAfter = await driver.state('window');
      runner.assert(windowAfter?.keyboard?.pane === shell.pane, 'the navigation leaves the keyboard on the shell', windowAfter);
    });

    await runner.step('after_a_command_shortcut_an_agents_click_still_opens_its_tab_in_the_tile', async () => {
      await driver.window.runInputDriver(['keycode', '--key-code', KEY_CODE_RIGHT_BRACKET, '--modifiers', 'command,shift']);
      await driver.click({ key: `tile.${TILE}.page.${desktop.id}` });
      await observer.waitFor(() => observer.desktop(desktop.id)?.active_pane_id === TILE, 'the browser tile is active');
      await browser('click', '--selector', '#blank');
      await observer.waitFor(() => tabs().length === 2, 'the agent\'s click opens a tab in the tile');
      await waitFor('#kept');
    });

    await runner.step('a_clicked_file_is_saved_to_downloads_and_the_page_stays', async () => {
      const folder = path.join(os.homedir(), 'Downloads');
      const names = [`${savedName}.html`, `${savedName} (1).html`];
      const saved = names.map((name) => path.join(folder, name));
      runner.registerCleanup('remove_saved_files', () => saved.forEach((file) => fs.rmSync(file, { force: true })));
      await browser('open', at('files'));
      await waitFor('#files');
      const tabsBefore = tabs().length;
      for (const [index, link] of ['#file', '#file-in-a-tab'].entries()) {
        await browser('click', '--selector', link);
        await driver.waitFor({ role: 'button', name: `Dismiss ${names[index]}` });
      }
      const contents = saved.map((file) => fs.readFileSync(file, 'utf8'));
      runner.assert(contents.every((content) => content === '<title>saved</title>'), 'both files are whole, and the second replaced nothing', { saved, contents });
      const { stdout: quarantine } = await exec('xattr', ['-p', 'com.apple.quarantine', saved[0]]);
      runner.assert(quarantine.trim(), 'macOS knows the file came from the web', quarantine);
      runner.assert((await snapshot()).title === 'files', 'the page stays');
      await driver.waitFor({ key: `tile.${TILE}.tabs.${desktop.id}.${tabsBefore}` }, { gone: true });
    });

    await runner.step('a_page_reopened_under_the_persons_keyboard_takes_their_typing', async () => {
      await driver.pressKey('mod+w');
      await observer.waitFor(() => tabs().length === 0, 'the close key closes the shown tab');
      await browser('open', at('other'));
      await waitFor('#kept');
      await browser('command', 'execute_script', '--params', JSON.stringify({ script: 'document.querySelector("h1").textContent = "closing"; setTimeout(() => window.close()); return 1', args: [] }));
      await waitText('Other heading');
      const read = (what) => what().catch((error) => ({ error: String(error?.stderr || error?.message || error) }));
      runner.registerFailureEvidence('reopened_page_typing', async () => runner.writeJson('reopened-page-typing.json', {
        page: await read(() => browser('command', 'execute_script', '--params', JSON.stringify({ script: TYPING_STATE, args: [] }))),
        window: await read(() => driver.state('window')),
        frontmost: await read(() => driver.frontmostBundleId()),
        screenshot: await read(() => driver.screenshot(path.join(runner.runDir, 'reopened-page-typing.png'))),
      }));
      await browser('command', 'execute_async_script', '--params', JSON.stringify({ script: KEPT_TAKES_KEYS, args: [], timeout: 5_000 }));
      await driver.window.runInputDriver(['wait_frontmost']);
      await driver.window.runInputDriver(['global_text', '--text', 'kept']);
      await waitText('Typed kept');
    });
  }

  if (chromium) {
    const run = (script) => browser('command', 'execute_script', '--params', JSON.stringify({ script, args: [] }));
    const restartBrowser = async () => {
      await driver.pressKey('mod+shift+k');
      await driver.typeInto(null, 'Restart browser');
      await driver.waitFor({ key: 'palette.row.command:browser-restart' });
      const before = requested.length;
      await driver.pressKey('Enter');
      return () => requested.slice(before);
    };

    await runner.step('restart_browser_brings_back_the_tabs_the_sign_in_and_what_each_tab_stored', async () => {
      await browser('open', at('page'));
      await waitFor('#page');
      await run('document.cookie = "signed-in=for-the-session; path=/"; localStorage.setItem("both", "local"); sessionStorage.setItem("tab", "first"); return 1');
      await browser('open', at('blank'));
      await waitFor('#blank');
      await browser('click', '--selector', '#blank');
      await waitFor('#kept');
      await observer.waitFor(() => leafOf(observer.desktop(desktop.id), TILE).tile_params === at('other') && tabs().some((tab) => tab.url === at('blank')), 'the link opens a tab the tile shows');
      await run('sessionStorage.setItem("tab", "second"); return 1');
      const kept = tabs().map((tab) => tab.id);
      const since = await restartBrowser();
      await observer.waitFor(() => since().includes('/other'), 'the shown tab loads its page again');
      await waitFor('#kept');
      const held = await run('return [sessionStorage.getItem("tab"), localStorage.getItem("both"), document.cookie].join(" ")');
      runner.assert(held.includes('second local') && held.includes('signed-in=for-the-session'), 'the shown tab has its storage and the session cookie', held);
      runner.assert(JSON.stringify(tabs().map((tab) => tab.id)) === JSON.stringify(kept), 'the tile keeps its tabs', { kept, now: tabs() });
      await driver.click({ key: `tile.${TILE}.tabs.${desktop.id}.${tabs().findIndex((tab) => tab.url === at('blank'))}` });
      await waitFor('#blank');
      const behind = await run('return sessionStorage.getItem("tab")');
      runner.assert(behind.includes('first'), 'the tab behind has its own storage once it shows', behind);
    });

    await runner.step('a_page_a_stuck_network_helper_never_loads_offers_a_restart_that_loads_it', async () => {
      const { pid } = client.readManifest();
      const networkHelper = async () => {
        const { stdout } = await exec('pgrep', ['-P', String(pid), '-f', 'utility-sub-type=network']);
        return Number(stdout.trim());
      };
      const stuck = await networkHelper();
      const offer = `tile.${TILE}.stuck.${desktop.id}`;
      await browser('open', at('page'));
      await waitFor('#page');
      await driver.waitFor({ key: offer }, { gone: true });
      process.kill(stuck, 'SIGSTOP');
      const before = requested.length;
      await browser('open', at('chat#stuck'));
      await driver.waitFor({ key: offer }, { timeoutMs: 20_000 });
      const stillOffered = () => driver.waitFor({ key: offer }, { gone: true, timeoutMs: 1_000 }).then(() => false, () => true);
      do await driver.click({ key: `${offer}.restart` }); while (await stillOffered()); // attn ignores a press in the offer's first half second.
      await observer.waitFor(() => requested.slice(before).includes('/chat'), 'the page loads through another helper');
      await waitText('Chat #stuck');
      runner.assert(await networkHelper() !== stuck, 'Chromium started another network helper');
    });

    await runner.step('restart_browser_lets_go_of_a_page_whose_script_never_ends', async () => {
      await browser('open', at('page'));
      await waitFor('#page');
      await run('setTimeout(() => { const ask = new XMLHttpRequest(); ask.open("GET", "/hangs", false); ask.send(); for (;;); }); return 1');
      await observer.waitFor(() => requested.includes('/hangs'), 'the script that never ends runs');
      const began = Date.now();
      const since = await restartBrowser();
      await observer.waitFor(() => since().includes('/page'), 'the page loads again', 20_000);
      const took = Date.now() - began;
      runner.assert(took < 8_000, 'the page comes back before the restart gives up on the last context', { took });
      await waitFor('#page');
    });

    await runner.step('a_quit_for_a_log_out_ends_the_app_and_keeps_what_a_page_just_stored', async () => {
      await browser('open', at('page'));
      await waitFor('#page');
      await run('localStorage.setItem("log-out", "kept"); return 1');
      const exited = client.launch.exited;
      await exec('osascript', ['-l', 'JavaScript', '-e', QUIT_FOR_LOG_OUT, client.bundleId]);
      await assertQuits(exited, LOG_OUT_QUIT_MS);
      await client.launchFreshApp();
      await client.waitForReady(20_000);
      await browser('open', at('page'));
      await waitFor('#page');
      const stored = await run('return localStorage.getItem("log-out")');
      runner.assert(stored.includes('kept'), 'the page finds what it stored just before the quit', stored);
    });
  }

  await runner.step('the_quit_key_ends_the_app', async () => {
    const { exited } = client.launch;
    await driver.pressKey('mod+q').catch(() => {});
    await assertQuits(exited, QUIT_TRIPWIRE_MS);
  });
  if (chromium) {
    await runner.step('chromium_left_no_copy_of_the_app_behind', async () => {
      const added = (await codeSignClones()).filter((clone) => !clonesBefore.includes(clone));
      runner.assert(added.length === 0, 'the run adds no code sign clone', { added });
    });
  }

  await runner.finishSuccess({ desktopId: desktop.id, shell });
} catch (error) {
  await runner.finishFailure(error);
  process.exitCode = 1;
}
