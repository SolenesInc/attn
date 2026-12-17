# In-app browser

The in-app browser is a tile that the user and their agents open and drive. An
agent opens a page beside itself, reads the page as a structured snapshot,
clicks and types, and captures screenshots or PDFs. The user watches the same
tile, navigates it, and signs in by hand when a site asks. Each desktop has at
most one browser tile, and the tile's cookies and storage outlive restarts.

## Sub-features

- `browser-open`: open a URL in the desktop's browser tile, navigate an existing one, or open an empty browser tile with its address field ready.
- `browser-navigate`: edit the address field, go back and forward in history, and reload the page.
- `browser-tabs`: open links in background tabs, switch tabs via the tab strip, keyboard, or sidebar, close the shown tab, and restore tabs across restarts.
- `browser-zoom`: zoom the focused page in, out, and back to actual size.
- `browser-snapshot`: read the page's URL, title, text, and interactive elements with references to act on.
- `browser-locate`: find or wait for an element by CSS, XPath, link text, role and name, text, label, placeholder, alt, title, or test id.
- `browser-input`: click, type into a field, press a key, or scroll the page.
- `browser-capture`: save a screenshot or a PDF of the page to a private file.
- `browser-cookies`: list the page's cookies; sign-ins persist across restarts.
- `browser-command`: call the WebDriver-shaped browser command API directly.
- `browser-chromium`: the experimental `browser_chromium_enabled` switch. From attn's next start, browser tiles' pages run on Chromium, the engine `internal/chromium/engine.lock` pins and the app carries; the Asks page and artifact tiles stay on WebKit.

## How to get to it

### People

- Open browser tile: ⇧⌘B (`browser.openTile`, Ctrl+Shift+B on Linux, rebindable) and palette `browser-tile` ("Open the browser") focus the current desktop's browser address field, docking a new tile beside the active tile when none exists (macOS only; `native/crates/attn-app/src/browser/mod.rs`). Refusals show `Could not open the browser: <why>`.
- Open links in browser tile (macOS): ⇧⌘-click an `http`/`https` link in a terminal tile (`native/crates/attn-app/src/browser/mod.rs`), or ⇧⌘-click / right-click "Open in browser tile" in a markdown tile, seed, Notebook, review prose, crew letter, or ask (`native/crates/attn-app/src/markdown/links.rs`). Showing a browser tile in the main window closes Asks, Manage crew, full Garden, and saved full Notebook; a popped-out tile closes nothing.
- Tile controls (`native/crates/attn-app/src/browser/view.rs`): "Browser address" field (`tile.tile-browser.address.<desktop>`, Enter navigates), "Reload browser" (`tile.tile-browser.reload`), pop-out button (`tile.tile-browser.popout`), "Close tile", and the page area (`tile.tile-browser.page.<desktop>`).
- Page clicks & tabs (`native/crates/attn-app/src/browser/mod.rs`, `native/crates/attn-app/src/keymap.rs`): ⌘-click or middle-click opens a link in a background tab; ⇧⌘-click opens it in the default browser. With multiple tabs, the "Browser tabs" strip (`tile.tile-browser.tabs.<desktop>`, tab keys `tile.tile-browser.tabs.<desktop>.<index>`) appears above the page; ⇧⌘[ (`browser.previousTab`) and ⇧⌘] (`browser.nextTab`) wrap across tabs.
- Focused page keys (`native/crates/attn-app/src/keymap.rs`): ⌘R reloads, ⌘[ and ⌘] go back and forward, and ⌘=, ⌘-, ⌘0 zoom.
- Close tab or tile: ⌘W (`session.close`) and File → "Close Pane" (`native/crates/attn-app/src/lib.rs`) close the shown tab while more than one tab exists, else the browser tile (also in popped-out tile windows).
- Sidebar (`native/crates/attn-app/src/sidebar/mod.rs`): tile row `sidebar.tile.<desktop>.tile-browser` holds hover buttons "Reload `<title>`" (`sidebar.tile.<desktop>.tile-browser.reload`) and "Close `<title>`" (`sidebar.tile.<desktop>.tile-browser.close`), plus multi-tab rows `sidebar.tile.<desktop>.tile-browser.tab.<tab id>` ("Show tab `<title>`", active tab valued `shown`).
- Where people see what agents do: the tile shows the page live beside the agent's tile. People enter credentials themselves; agents are told not to.
- Their own shell: the `attn browser` verbs below (targeting the current desktop of the most recently used profile when `--session` is omitted).
- Chromium engine: the "Chromium browser tiles" switch in Settings → Experimental (`settings.flag.browser_chromium_enabled`), palette `feature-browser_chromium_enabled` ("Turn on Chromium browser tiles"), or `attn settings set browser_chromium_enabled true`. Under the switch, the notice `settings.chromium.engine` says what browser tiles run on: "Browser tiles run on Chromium.", "Browser tiles run on Chromium when attn next starts.", "This build of attn has no Chromium engine, so browser tiles run on WebKit.", "Chromium did not start: `<why>`. Browser tiles run on WebKit.", or that Chromium failed when attn last started. With the switch turned off while tiles run on Chromium, it reads "Browser tiles go back to WebKit when attn next starts."

### Agents

- `attn browser` (`internal/catalog/content/browser.yaml`, `cli/attn/src/commands/browser/mod.rs`, `internal/daemon/commands_browser.go`; each verb takes `--session <id>`):
  - `open <url>`, `snapshot`, `find --using <strategy> --value <value> [--name <name>] [--all]`, `wait --using <strategy> --value <value> [--state attached|visible|hidden|detached] [--timeout <ms>]`
  - `click --selector <css>|--element <id>`, `type --selector <css>|--element <id> --text <text>`, `press --text <key>`, `scroll [--x <px>] [--y <px>]`
  - `reload`, `back`, `forward`, `cookies`, `command <action> [--params <json>]`, `screenshot [path]`, `pdf [path] [--params <json>]`
- MCP tools: every verb except `wait` as `browser_<verb>` over `/mcp` (`browser_wait` is omitted; use `browser_snapshot` or `browser_find`). Captures default to `attn-browser.png` or `attn-browser.pdf` in the session's start folder (mode 0600) and print the absolute path.
- Prompts: `attn skill --reference browser` (`internal/prompts/content/skills/attn/references/browser.md`) and `internal/prompts/content/skills/attn/SKILL.md`.

## Driving it

On macOS the page view is not in the accessibility tree and `bridge shot` omits it: read page state with `attn browser snapshot` and verify visually with `screencapture` or a VM recording. Clicking the page focuses it and activates its tile; overlays (palette, dialogs, menus, popovers, callouts, drags) hide the page while open. An ask's web link opens in the Asks panel's own view and never moves the browser tile ([asks.md](asks.md) `ask-panel`).

Preconditions:

- On macOS, in the VM ([macOS VM](../../../../docs/internal/macos-vm.md)), use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says. The app is the browser host. Without the app, every verb but `open` fails.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-browser.XXXX) && echo "export P=$P" >> $DRIVE_ENV`. Save `page.html` in it as `<title>Drive page</title><h1>Drive heading</h1><input aria-label="Search"><button onclick="document.querySelector('h1').textContent='Clicked '+document.querySelector('input').value">Go</button><a href="other.html">Other</a>`, and `other.html` as `<title>Other page</title><h1>Other heading</h1>`. The headings differ from the titles so a text wait matches the page, not its `<title>`.
- Start a local page server with `{ python3 -m http.server 8765 --bind 127.0.0.1 --directory $P & echo "export SRV=$!" >> $DRIVE_ENV; }`. Stop it at the end with `kill $SRV`.
- Make an agent folder with `A=$(mktemp -d /tmp/drive-attn-browser-agent.XXXX) && echo "export A=$A" >> $DRIVE_ENV`, and save this fixture as `$A/.attn-mock-agent.json`:

```json
{"version": 1, "turns": [
  {"includes": "web-open", "actions": [
    {"type": "attn", "args": ["browser", "open", "http://127.0.0.1:8765/page.html"]}]},
  {"includes": "web-snapshot", "actions": [
    {"type": "attn", "args": ["browser", "wait", "--using", "css", "--value", "h1", "--state", "visible"]},
    {"type": "attn", "args": ["browser", "snapshot"]}]},
  {"includes": "web-find", "actions": [
    {"type": "attn", "args": ["browser", "find", "--using", "role", "--value", "button", "--name", "Go"]}]},
  {"includes": "web-type", "actions": [
    {"type": "attn", "args": ["browser", "type", "--selector", "input", "--text", "drive"]}]},
  {"includes": "web-click", "actions": [
    {"type": "capture", "name": "el", "pattern": "(attn-element-[0-9]+)"},
    {"type": "attn", "args": ["browser", "click", "--element", "{{el}}"]},
    {"type": "attn", "args": ["browser", "wait", "--using", "text", "--value", "Clicked drive", "--state", "visible"]}]},
  {"includes": "web-keys", "actions": [
    {"type": "attn", "args": ["browser", "press", "--text", "Tab"]},
    {"type": "attn", "args": ["browser", "scroll", "--y", "200"]}]},
  {"includes": "web-history", "actions": [
    {"type": "attn", "args": ["browser", "click", "--selector", "a"]},
    {"type": "attn", "args": ["browser", "wait", "--using", "text", "--value", "Other heading", "--state", "visible"]},
    {"type": "attn", "args": ["browser", "back"]},
    {"type": "attn", "args": ["browser", "wait", "--using", "css", "--value", "input", "--state", "visible"]},
    {"type": "attn", "args": ["browser", "forward"]},
    {"type": "attn", "args": ["browser", "wait", "--using", "text", "--value", "Other heading", "--state", "visible"]},
    {"type": "attn", "args": ["browser", "reload"]},
    {"type": "attn", "args": ["browser", "command", "get_title"]}]},
  {"includes": "web-cookies", "actions": [
    {"type": "attn", "args": ["browser", "cookies"]}]},
  {"includes": "web-capture", "actions": [
    {"type": "attn", "args": ["browser", "screenshot", "shot.png"]},
    {"type": "attn", "args": ["browser", "pdf", "page.pdf"]}]}
]}
```

- Also save `find.html` in `$P` as `<title>Find page</title><h1>Find heading</h1><input aria-label="Search"><div id="find" hidden>Find box</div><a href="other.html">Other</a><script>addEventListener('keydown',e=>{if(e.metaKey&&e.key==='f'){e.preventDefault();document.getElementById('find').hidden=false}})</script>`, and keep a second agent waiting and a second desktop for the **Keys** step.
- For **Agent input on Chromium**, save `trusted.html` in `$P`. Its field and button act only on events whose `isTrusted` is true, and it counts both kinds: `<title>Trusted page</title><h1 id="said">Nothing yet</h1><input aria-label="Name"><button>Go</button><p id="count">trusted 0, untrusted 0</p><script>const said=document.getElementById('said'),count=document.getElementById('count'),field=document.querySelector('input');let trusted=0,untrusted=0;const act=(e,text)=>{e.isTrusted?trusted++:untrusted++;count.textContent='trusted '+trusted+', untrusted '+untrusted;if(e.isTrusted)said.textContent=text()};field.addEventListener('input',e=>act(e,()=>'Typed '+field.value));field.addEventListener('keydown',e=>{if(e.key==='Enter')act(e,()=>'Pressed Enter on '+field.value)});document.querySelector('button').addEventListener('click',e=>act(e,()=>'Clicked Go with '+field.value))</script>`.
- Start the agent on the current desktop with `wsctl add-session --cwd $A --agent claude --label web-agent --id web-agent --place`. `<agent>` is its `runtime_id` in `wsctl list`.

- **An agent opens a page.** Run `wsctl input --id <agent> --text "web-open" --enter`. `./attn agent peek web-agent` shows `opened http://127.0.0.1:8765/page.html`. In `wsctl list`, the current desktop's `tree_json` holds a tile whose `tile_kind` is `browser` and whose `tile_params` is that URL, and `bridge wait '{"target":{"key":"tile.tile-browser.page.<desktop>"}}'` answers.
- **Snapshot.** Run `wsctl input --id <agent> --text "web-snapshot" --enter`. The turn waits for the page's heading, then peek shows JSON with `"title": "Drive page"` and `elements` for the input, the button and the link, each with an `attn-element-` reference.
- **Find, type, click and wait.** Run `wsctl input --id <agent> --text "web-find" --enter`: peek shows the button's reference, such as `{"element-6066-11e4-a52e-4f735466cecf":"attn-element-<n>"}`. Run `wsctl input --id <agent> --text "web-type" --enter`, then `wsctl input --id <agent> --text "web-click attn-element-<n>" --enter`. Peek shows no error, and a new snapshot reads `Clicked drive` in its `text`.
- **Keys and scroll.** Run `wsctl input --id <agent> --text "web-keys" --enter`. Peek shows both commands answered without error.
- **History.** Run `wsctl input --id <agent> --text "web-history" --enter`. The link click, back, forward and reload each wait for the page they land on. Peek ends with `Other page` from `get_title`, and `wsctl list` shows `tile_params` on `other.html`.
- **Cookies.** Run `wsctl input --id <agent> --text "web-cookies" --enter`: peek shows the cookie list, empty for this page.
- **Captures.** Run `wsctl input --id <agent> --text "web-capture" --enter`. Peek shows two absolute paths ending in `/shot.png` and `/page.pdf`. `file $A/shot.png` prints PNG, `file $A/page.pdf` prints PDF, and `stat -f %Lp $A/shot.png` prints `600`.
- **The browser key.** Close the browser tile, press ⇧⌘B in the VM: a browser tile with an empty address field docks right of the active tile with the field focused, and `wsctl list` shows its `tile_params` empty. Type `127.0.0.1:8765/page.html` and press Enter: the page loads and `tile_params` holds the URL. Click the agent's tile and press ⇧⌘B again: no second tile docks, and the field has the keyboard with its address selected. Open the palette, type `Open the browser`: the same.
- **Two desktops.** Open a page on desktop 1, then a different page in the browser tile of a second desktop. Press each desktop's browser row in the sidebar in turn: each tile shows its own page, and ⇧⌘B and a typed address on one desktop leave the other's page where it was. `bridge shot` leaves the page out, so capture the window with `screencapture -x -o -l<id>`, `<id>` from `bridge native_windows`.
- **Before the page paints.** Serve a page that answers after a few seconds and open it in desktop 1's browser tile. Press the keys of two other desktops in turn, so desktop 1's page unloads, then capture the window in a loop with `screencapture` while pressing desktop 1's key: the page area shows the tile's background until the page draws, never WebKit's white or gray, and a page with no CSS background still shows white once loaded.
- **The person navigates.** Run `bridge press '{"target":{"key":"tile.tile-browser.address.<desktop>"}}'`, press `mod+a`, type `127.0.0.1:8765/page.html` and press `Enter`. The field reads `http://127.0.0.1:8765/page.html`, `wsctl list` shows `tile_params` there, and `web-snapshot` shows `"title": "Drive page"`. Press `tile.tile-browser.reload`, then hover the sidebar row `sidebar.tile.<desktop>.tile-browser` and press its `sidebar.tile.<desktop>.tile-browser.reload`: each reloads the page, and the page stays where it is.
- **The person's shell.** Run `./attn browser open http://127.0.0.1:8765/other.html`. It prints `opened http://127.0.0.1:8765/other.html` and exits 0, the same tile navigates to `other.html`, and `wsctl list` shows `tile_params` there. `./attn browser snapshot --session web-agent` prints the snapshot, titled `Other page`, from the instance shell.
- **Keys.** Open the page with `./attn browser open http://127.0.0.1:8765/find.html --session web-agent`. In the VM, activate the app and click the page. Click the link: `Other heading` shows. Press ⌘[: `Find heading` shows. Press ⌘]: `Other heading` shows. Press ⌘[ again, type `abc` into Search and press ⌘R: Search is empty. Press ⌘F: `Find box` shows. Press ⌘J: the waiting agent's tile becomes the active one. Click the page again and press ⌘1 from the other desktop: desktop 1 shows.
- **Tabs and link keys.** Save `links.html` in `$P` as `<title>Links page</title><h1>Links heading</h1><a id="plain" href="other.html">Plain</a> <a id="blank" href="page.html" target="_blank">Blank</a>`, and open it with `./attn browser open http://127.0.0.1:8765/links.html --session web-agent`. In the VM, ⌘-click Plain: the page stays on `Links heading`, a strip with two tabs shows above it, and `wsctl list` keeps `tile_params` on `links.html`. ⌘-click Blank and middle-click Plain: each adds a tab and the page stays. Press a tab in the strip, or ⇧⌘]: that tab's page shows, the address field and `tile_params` follow it, and `web-snapshot` reads its title. ⌘W closes the shown tab; at one tab the strip goes, and the next ⌘W closes the tile. ⇧⌘-click Plain: the VM's default browser opens `other.html` and the tile stays as it was. A plain click on Plain goes to `Other heading` in place.
- **Tabs across a restart.** With three tabs from the recipe above and the second one shown, `wsctl list` shows the tile's `tabs`, three with an `id` each, and `tab_shown` 1, and the sidebar has a row per tab under the tile's row. Quit the app and launch it again: the strip shows the same three tabs, in order, with the second shown, and `ps -axo comm | grep -c com.apple.WebKit.WebContent` counts one process for the tile, as only the shown tab loads. Press another tab's row in the sidebar: that tab shows and the count rises by one. Close tabs down to one: `tabs` leaves the tree and the rows go.
- **Close with ⌘W.** In the VM recording, click the page, then press ⌘W: the browser tile closes and the agent's tile stays. With the address field focused, ⌘W closes the browser tile too. A further agent `web-snapshot` fails with an error that ends `browser_control: no browser tile is open for that session`.
- **Close from the sidebar.** Open the page again with `./attn browser open http://127.0.0.1:8765/page.html --session web-agent`. Run `bridge hover '{"target":{"key":"sidebar.tile.<desktop>.tile-browser"}}'` and `bridge press '{"target":{"key":"sidebar.tile.<desktop>.tile-browser.close"}}'`: the tile leaves `wsctl list`.
- **Popped out.** Open the page again and pop the browser tile out with its header's pop-out button, `tile.tile-browser.popout`. In the VM recording, the page shows in the tile window. Send `web-snapshot` and check that peek shows the snapshot. Switch to the main window and press ⇧⌘B. The tile window comes forward with its address selected. Repeat from the **Open the browser** palette command in the main window. Click a link in the page, then press ⌘[ in the tile window to go back. Close the tile window. The tile returns to its desktop showing the same page, and ⌘] goes forward again.
- **Under overlays.** Open the palette over the tile, then a callout (`./attn callout show --session web-agent desktops "Here"`): the page hides under each and comes back when it closes, in the VM recording.
- **The Chromium engine.** The app's `Contents/Frameworks` holds `Chromium Embedded Framework.framework` beside the `attn-app Helper*.app` helpers. With the switch off and a browser tile open, `vmmap <app pid> | grep -c 'Chromium Embedded'` prints 0 and no process has the instance's `attn-app` as its parent. Run `./attn settings set browser_chromium_enabled true`: in Settings → Experimental (`mod+,`, then `settings.nav.experimental`), `settings.chromium.engine` reads "Browser tiles run on Chromium when attn next starts." Quit and launch the app: it reads "Browser tiles run on Chromium.", and no process has `attn-app` as its parent until a browser tile shows a page. Then `ps -axo pid,ppid,command` lists children of `attn-app` with `--type=gpu-process`, `--utility-sub-type=network.mojom.NetworkService`, `--utility-sub-type=storage.mojom.StorageService` and a `--type=renderer` per loaded page, none with `--no-sandbox`. The recipes above pass on Chromium. A page's popup, such as a "Sign in with" button's `window.open`, opens as a tab whose page keeps `window.opener`; when it closes itself on `window.close()`, the tile shows the tab that opened it. With a page shown, press ⌘Q, choose Quit in the app menu, or run `osascript -e 'quit app "<app>"'`: within 2 s the app and every `attn-app Helper` process are gone and no `attn-app` crash report appears, and after a relaunch a cookie the page set just before the quit, such as a sign-in's, is still there. The same holds with a popup tab open and with the tile popped out.
- **Agent input on Chromium.** With the browser tile on screen, run `./attn browser open http://127.0.0.1:8765/trusted.html`, then `./attn browser type --selector input --text drive`, `./attn browser press --text Enter` and `./attn browser click --selector button`, each followed by `./attn browser snapshot`. On Chromium the snapshot's `text` reads `Typed drive`, then `Pressed Enter on drive`, then `Clicked Go with drive`, ending at `trusted 7, untrusted 0`. On WebKit each verb exits 0 too, but the heading stays `Nothing yet` and only the untrusted count rises. Press ⇧⌘H, so the tile is off screen, and run `./attn browser type --selector input --text hidden` and `./attn browser screenshot hidden.png`: on Chromium the PNG shows `Typed hidden`, and `bridge state '{"of":"window"}'` still shows Home with the keyboard where it was. Quit and launch the app on Home, so the restored tile has never been on screen: on Chromium a type and a screenshot work the same, and on WebKit the screenshot fails.
- **Refusals.** `./attn browser open file:///etc/hosts` exits 1 with `open_browser: only http and https urls are supported`. `./attn browser find` exits 1 with `browser find: --using and --value are required` and the usage line.
- **Proof.** In `$P`, keep each `./attn` command's output and exit code, `./attn agent peek web-agent` after each agent step, `wsctl list` after the open, the person's navigation and the close, the screenshot and PDF the agent saved, and the VM recording of the page, the focus handoff and the close. Name each file for its way in, such as `browser-agent-snapshot-peek.txt`.

## Contexts

- **Durability across restarts**: the browser tile, its last URL, its tabs (with the same tab shown), local storage (on Chromium, within the limits under **The Chromium engine**), persistent cookies, and session cookies survive restarts. Sign-outs clear saved session cookies immediately on HTTPS (and on next request, navigation, or quit on plain HTTP), so relaunching does not sign the user back in.
- **Linux**: `browser.openTile` is Ctrl+Shift+B (not active in the Linux app, which does not host pages and shows "Browser tiles are not available in this app on this platform yet."). `attn browser` works from Linux CLI/daemon, but every verb except `open` fails with `no in-app browser host is connected` unless a macOS app is connected to that daemon.
- **Outposts**: the browser tile lives on a home desktop and loads in the app on the user's machine, so `localhost` refers to the user's machine, not an outpost.
- **Profiles**: the tile opens on a desktop of the caller's profile, and `--session` targets that session's profile.
- **The shelf**: an off-screen browser tile keeps its page loaded while hidden, so `attn browser` verbs continue working and bringing it back on screen does not reload it. On Chromium, an agent's input or screenshot on an off-screen page draws the page inside a clip of no size, so the person sees nothing, from two frames before the verb to two frames after it; a page never on screen takes the window's size for it. A popped-out tile stays loaded across desktop switches and returns with its history intact.
- **Performance and idle cost**: closing a browser tile frees its web views and their WebContent processes; restored background tabs stay unloaded until shown. Hidden or covered tiles (including under callouts, [callouts.md](callouts.md)) hide their native view. Nothing measures an idle browser tile's cost.
- **Harnesses**: every harness drives the browser with the same `attn browser` verbs and reads the same reference.
- **The Chromium engine**: the switch is a home setting, so every macOS app of the home moves browser tiles to Chromium at its next start when its build carries the engine. `make install` builds carry it and its helpers inside the app, about 340 MB, fetched once per pin into `~/Library/Caches/attn/chromium/<sha256>`. A build that cannot fetch it warns and carries none, as do builds signed with a Developer ID, the release, for now; Linux has none. The helpers run in Chromium's sandbox, which lets them read only inside the app. Each attn profile keeps its own sign-ins in `~/Library/Application Support/<bundle id>/browser/chromium/profile-<profile id>`. Chromium starts with the first browser tile's page. An agent's click, type, press and scroll reach a Chromium page through Chrome's protocol as a person's input, whose events read `isTrusted`, while WebKit's come from the page script and read untrusted, as do Chromium's for a select or a date, time, color or range input, whose value the page script sets; a scroll that names no point wheels at the centre of the selected frame. Chromium draws nothing while macOS hides attn's window, such as on another Space or minimised, so there an agent's input and screenshots on Chromium fail after 3 s with `the page drew no frame within 3 s`, where WebKit's script input still works. However attn quits, it writes Chromium's cookies and exits without Chromium's own shutdown; the helpers exit with it. So local storage written in the last 5 s before a quit is lost, and a helper that dies mid-write can tear the profile's `Local Storage/leveldb` log, after which each launch logs `Corruption: checksum mismatch` in its `LOG` and drops the later writes. When Chromium stopped attn as it last started, browser tiles stay on WebKit until the switch goes off and on. The memory samples and perf scripts list the helpers by role: `chromium_renderer`, `chromium_gpu`, `chromium_network`, `chromium_storage`, `chromium_utility`.
- **Keyboard and native input**: while the page holds focus, keys split by action (rebound keys follow their action). attn keeps navigation keys: ⌘W, ⌘Q, ⌘N, ⌘T, ⌘1–⌘9, ⌘J, ⇧⌘J, ⌘G, ⌘⌥ arrows, ⇧⌘O, leader chords, and other attn bindings. The page keeps in-page and edit keys: ⌘F, ⌘B, ⌘K, ⌘D, ⌘↑, ⌘↓, ⌘↵, ⌘A, ⌘C, ⌘X, ⌘V, ⌘Z, and ⇧⌘Z. ⌘R reloads, ⌘[ and ⌘] navigate page history, and ⌘=, ⌘-, ⌘0 zoom the page.

## Tests

- Wire: `native/crates/attn-app/tests/wire/browser.rs`, `native/crates/attn-app/tests/wire/browser_engine.rs` (which engine runs each page, the launch guard), `internal/daemon/browser_wire_test.go`.
- Scenario: `native-browser`, `native-browser-chromium` (the bundled Chromium engine), `native-browser-session-cookies`.
- Kernel: `native/crates/attn-app/tests/page_keys.rs`, `native/crates/attn-app/src/browser/cef/input.rs` (an agent's keys and actions as Chrome input), `native/browser-runtime/test/runtime.test.mjs` (the page script).

## Gotchas

- On Chromium an agent's click lands at the centre of the element's first box, as a person's does, and is refused with `element click intercepted: <div#banner> is on top of the element's centre and would get the click` when another element covers that point; on WebKit the click reaches the element under the cover. Its `type` and `clear_element` are likewise refused on a field that does not take focus or is read-only.
- A link, form or `window.open` aimed at a frame of the page loads in that frame. A new window loads in the tile when the main frame asks for it after a click or key press, an agent's `click` included; without one nothing opens, as in Safari (`native/crates/attn-app/src/browser/mac.rs`).
- A new window a frame of a web page asks for after a press (link, `window.open` or form) opens a background tab, so it never replaces the page. The tab loads only the address, so a POST form's body is not sent. A tile that holds 32 tabs ignores its frames. Artifact pages send a pressed link to the default browser instead.
- The page's user agent names the installed Safari's version, so sites that admit only known browsers, such as Slack, take it for Safari.
- An agent opening and driving the browser does not take the user off Home. Show the tile's desktop before navigation or page-focus checks.
- Mock browser JSON is one long line, and the terminal can wrap inside a title or an element reference. Read the logical JSON across screen rows instead of waiting for an unbroken fragment.
- With only the daemon, `attn browser open` places the tile and exits 0, and every other verb fails with `browser_control: no in-app browser host is connected`. Launch the app first.
- attn loads a desktop's browser tile only while that desktop is the current or the previous one, or while the tile is popped out into its own window. Verbs on any other desktop fail after 5 seconds with `the browser tile on desktop <id> is not loaded`, until the user opens that desktop.
- Verbs before `open` fail with `no browser tile is open for that session`. Each desktop holds one browser tile. A second `open` navigates that tile instead of adding one.
- Element references come from one page load. After navigation or reload, find the element again. A read-only `wait` keeps checking the requested condition across navigation within its original timeout. The `wait` does not reuse an element reference from the old document.
- A verb that follows `open` or a navigation can reach a page that has not loaded. Wait on something the new page shows (`attn browser wait --using css --value h1 --state visible`) before reading the page. A text wait checks the first element with that text, which can be the page's `<title>`, so wait on text that only the body holds.
- Going back can restore the page as it was left, edits included. Wait on an element that tells the pages apart, not on text the page changes itself.
- `screenshot` and `pdf` write to the folder `attn` runs in, `attn-browser.png` or `attn-browser.pdf` by default, and replace a file of that name.
- A recipe that points at a public site depends on the network, so serve local pages instead.
