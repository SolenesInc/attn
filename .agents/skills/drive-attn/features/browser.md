# In-app browser

The in-app browser shows a web page in a tile beside your agents, and you and they can both drive it. When a site asks for a sign-in, you sign in inside the tile, and it survives restarts. Only the macOS app shows pages.

- **People:**
  - `browser.openTile`, Browser page in the launcher, and the palette's "Open the browser" go to the address field of the desktop's browser tile, creating it if needed.
  - ⇧⌘-click on a web link in attn opens it in the browser tile, as does "Open in browser tile" in the link's menu ([markdown.md](markdown.md), [terminals.md](terminals.md)). A module can also open one there ([modules.md](modules.md)).
  - When the tile's header is too narrow, it leaves out DevTools (Chromium) first, then find, pin, and favorite.
  - The sidebar lists browser tiles and their tabs ([sidebar.md](sidebar.md)).
  - A tab's × and a middle-click close it, in the strip or the sidebar, unless it is pinned. The sidebar also closes a tab whose page is not loaded.
  - `browser.reopenTab` brings back the tab or tile that the person closed last, up to ten closes for each profile until attn quits. Its palette command works anywhere.
  - `browser.newTab`, `browser.find`, and the key of `browser.reopenTab` work only when a browser tile has keyboard focus. Elsewhere on macOS, ⇧⌘T runs `board.open`. `browser.previousTab`, `browser.nextTab`, and `browser.togglePin` also work while another tile on the desktop has keyboard focus.
  - `ui.actionMenu` finds any browser tab in the profile and goes to that tab ([palette.md](palette.md)).
  - **Settings → Browser** holds the "Chromium browser tiles" switch, the engine's state, and browser history. While browser tiles run on Chromium and the switch is on, that page also shows camera and microphone choices, Chrome extensions, and **Import from Chrome**.
  - **Restart browser** also stands above a page that Chromium stopped loading (Differs says when). It does what the palette's command does ([palette.md](palette.md)).
  - The [guide to tiles](../../../../docs/guide/reference/desktops.md#tiles) explains the tile to the user.
  - In their own shell, people run the same commands as agents. Without `--session`, a command acts on the current desktop of the most recently used profile.
- **Agents:**
  - Agents run `attn browser` to open and act on a page. Their scripts have the same functions, without `browser_wait`.
  - Agents read `attn skill --reference browser` for the in-app browser.
  - Agents have no way to see or reopen a closed tab, add an extension, import from Chrome, answer a camera or microphone question, read or cancel a download, or restart the browser ([palette.md](palette.md)).
- **Triggers:** None.

## Differs

- **Linux:** the app draws the browser tile, its tabs, and its address field, but shows no page. There, `browser.openTile` and `browser.reopenTab` do nothing, and the launcher has no Browser page. `attn browser open` places the tile, and every other browser command fails unless a macOS app is connected to the same daemon.
- **Outposts:** an agent on an outpost cannot run `attn browser`. Pages load on the user's machine, so `localhost` is that machine.
- **Profiles:** each profile keeps its own sign-ins, history, favorites, and extension data. Profiles share one list of extensions, unless **Settings → Browser** gives a profile its own, which starts as a copy. A command on a tile in a profile that the window is not showing fails with "is not loaded" until the user opens the tile's desktop once, unless an agent used the page before.
- **Which pages stay loaded:** attn keeps pages loaded for the current desktop, the previous desktop, and popped-out tiles. It also keeps up to eight other pages that agents used, each for eight hours after its last use. When attn unloads an agent's page, anything typed in it is lost. The agent's next command, unless it is `open`, fails once with the reason, and the one after it runs on the reloaded page.
- **Pinned tabs:** links and an agent's `open` go to an unpinned tab first, otherwise to an empty tab, and add a new tab only when neither exists. If an empty tab is on screen, however, a link that the user opens loads there instead. Agents' other commands act on the tab on screen, but `back` and `forward` fail on a pinned one. Agents' clicks on links there work as the user's do.
- **An empty tab:** a new tab without an address lives only in the app and has no row in the sidebar. Agents keep acting on the tab behind it.
- **New windows:** when a click makes a page ask for a new window, such as a "Sign in with" popup, Chromium opens a tab that stays linked to the first page. On WebKit, the new address replaces the page, or opens in another tab when the page is pinned or an embedded frame asked. Without a click, WebKit opens nothing, and Chromium lets the address replace an unpinned page.
- **Pages out of sight:** a page the user cannot see draws nothing. For a screenshot or PDF, attn first lets it draw for up to two seconds without showing it. A page dialog waits for the agent (`get_alert_text`, `accept_alert`) when an agent's command raises it, or when an agent's page is out of sight. If no command raised the dialog, attn dismisses it when the page shows again.
- **WebKit and Chromium:** browser tiles run on WebKit unless `browser_chromium_enabled` is on, and a change to that setting takes effect when attn next starts. Each engine keeps its own sign-ins, so the user looks signed out after a change. When Chromium cannot start, browser tiles run on WebKit, and a line above each page says why.
- **When Chromium stops loading pages:** with `browser_restart_enabled` on, a line above the page says so and offers **Restart browser**. It comes when the shown tab has had no page for 5 seconds, or when its page has been loading for 10 seconds and Chromium's network process then does not answer within 3 seconds. A slow site alone does not bring it, and neither does a running restart. attn asks Chromium once for each load.
- **Only on Chromium:** `browser.devTools`, downloads to `~/Downloads`, the camera and microphone question, extensions, **Import from Chrome**, passkeys from a phone or a USB security key, and the history behind the address field's suggestions.
- **Agents' input:** on Chromium, a page treats an agent's clicks and keys as a person's, and a click on a covered element is refused with "element click intercepted". On WebKit, an agent's events are untrusted, so a page that checks `isTrusted` ignores them, and a click on a covered element still reaches it.
- **History:** attn records only pages that the user opened or clicked to. If a page loads after an agent opened or acted on its tab, that page stays out of history even if the user then clicks in it. Any page the user goes to from there is recorded.
- **Keyboard:** while a page has keyboard focus, attn handles most keys that move between tiles, tabs, and desktops. The page gets the editing keys, `ui.actionMenu`, `terminal.splitVertical`, `terminal.toggleZoom`, `session.prev`, `session.next`, and `session.toggleSidebar`. `session.refreshPRs` reloads the page, `session.historyBack` and `session.historyForward` step through the page's history, and the font size actions zoom the page. The page gets the find key first, and attn's find bar opens only when the page does not handle the key.
- **Overlays:** attn hides the page while the palette, a dialog, a menu, a callout, or a drag is over the window, because macOS draws a browser page above everything else in the window. A notice shows through the page instead. Opening a link in the browser tile, like `browser.openTile`, closes Asks, Manage crew, Settings, the full Garden, and the full Notebook, unless the tile is popped out.

## Traps

- **What the checks prove:** on Linux, a stand-in app loads the checks' pages in headless Chromium with attn's page script. That proves the commands, the daemon, and the page script, but not the macOS app's pages. A check whose title starts with "On Linux" fails on a Mac.
- The checks need Node and Chromium ([artifacts.md](artifacts.md) says how to install it).
- Both `open` and a click on a link return before the new page has loaded. First run `attn browser wait` for text that only its body shows, because a wait for text can match `<title>`.
- An element reference is valid for one page load only.
- If you move a browser tile to a desktop that has one, agents' commands still act on the first. Only `--tile`, which needs `modules_enabled`, reaches the moved tile. After the first tile closes, commands without `--tile` say that no browser tile is open.
- Neither `bridge shot` nor `scripts/vm shot` captures the browser page, and the page is not in the accessibility tree. Read the page with `attn browser snapshot`, and take a picture from `scripts/vm record`.
- `bridge key` does not reach the page, so a check of its keys needs system input.
- **Known fault:** in Chromium, `attn browser back` can fail with "Inspected target navigated or closed" even though the page went back, so read its address instead of the exit code.
- **Known fault on Linux:** after someone types an address in the browser tile, the address field keeps showing it even when an agent opens another page. Read the address with `wsctl list`. A relaunch corrects the field.

## By hand

These steps need a macOS VM ([macOS VM](../../../../docs/internal/macos-vm.md)), and the steps that say so need Chromium tiles. Serve every page from a local server.

- **Open a tile:** press `browser.openTile` on a desktop with no browser tile. An empty one docks right of the active tile with keyboard focus in its address field. Press it again from a terminal: no second tile docks, and the address is selected. When the tile is popped out, the key brings its window forward.
- **Links:** in a browser page, ⌘-click a link. A tab opens behind the current page. A ⇧⌘-click there opens the link in the default browser, and on a web link in a terminal or a document, in the browser tile.
- **Back and forward:** follow a link in a new browser tile, press back, and ⌘-click forward. The next page opens in a tab behind it.
- **Tabs and a restart:** open three tabs, show the second tab, and relaunch the app. They return in the same order with the second shown, and any empty tab is gone.
- **Close and reopen tabs:** open five tabs. In the strip and the sidebar, close a tab behind the shown one with its × and one with a middle-click (system input). The shown page stays. Click in the page and press the key of `browser.reopenTab` (system input): the tabs return to their places, newest first, and then a notice says none is left. Close the tile, and the palette command brings it back whole. Also on Chromium.
- **Pinned tabs, favorites, and names:** pin the only tab, then run `attn browser open`. The new page opens in a second tab. `session.close` and a middle-click leave it open, and a notice says so. Rename the pinned tab, star a page, and rename the favorite. Another desktop's browser tile shows the favorites bar too, and both names survive a relaunch.
- **Find:** press the find key in a long page (system input). The find bar counts and marks matches, and its buttons step through them. It stays closed on a page that handles the key itself.
- **Pages that stay loaded:** have agents type in browser pages on eleven desktops, one after another. A command on the page that went unused longest fails once with "attn unloaded the browser tile's page to free memory", while the others still hold what was typed.
- **A page out of sight:** serve a page that fades from red to blue when a script changes it. Go to another desktop, change the page with `attn browser command execute_script`, and take a screenshot. It is blue, and the desktop on screen stays the same.
- **The "Chromium browser tiles" switch:** turn it on. The line under it says that the tiles run on Chromium when attn next starts, and after a relaunch that they do. Within two seconds after pressing `app.quit`, no `attn-app Helper` process remains.
- **DevTools (Chromium):** the window that `browser.devTools` opens follows the shown tab and closes when the tile closes.
- **Passkeys (Chromium):** on a page at `http://localhost`, not `127.0.0.1`, press a button that calls `navigator.credentials.get`. Chromium's dialog offers a phone or tablet and a USB security key. Choose the phone, answer the Bluetooth question either way, and cancel. attn keeps running.
- **Downloads (Chromium):** click a link to a file. It arrives in `~/Downloads`, and a strip under the page offers to open it. Close the tile during a slow download: a notice says that it continues.
- **Camera and microphone (Chromium):** start the app from the instance shell with `ATTN_TEST_CAPTURE=fake`, which gives Chromium a made-up camera, and click a button that calls `getUserMedia`. The question names the site, and a press during its first half second does nothing. After Allow, the page gets the device, a strip under it says so, and attn does not ask about that site again. **Settings → Browser** changes or removes the choice; once removed, attn asks again. When macOS refuses attn the device, a notice above the page says so and offers System Settings.
- **Extensions (Chromium):** in **Settings → Browser**, **Open Web Store** or a typed name opens the Chrome Web Store and closes Settings, also with the tile popped out. The bar on an extension's page, or its link in Settings, downloads it from Google, so ask the user first. A change needs ten seconds of attn running, then a restart. After that restart it also runs in a second profile, even one that never showed a browser tile. Give one profile its own list and remove the extension there: after a restart it still runs in the other. A profile made since the last change needs a restart after its first browser tile.
- **Import from Chrome (Chromium):** a named instance reads only `<data-dir>/test-chrome` and the Keychain entry `attn-<name> Test Chrome`, so put a made-up Chrome profile there. After the import, the sites you pick are signed in and the others are not.
- **Chromium's Keychain entry:** the instance shell sets `ATTN_TEST_KEYCHAIN=none`, which keeps the app away from the Keychain. To see macOS ask for access, use your own VM (`scripts/macvm up --alone`) and the app that `scripts/vm up` starts. After Deny, browser tiles run on WebKit and say why. After Always Allow, the sign-ins return. Starting a named instance once without `ATTN_TEST_KEYCHAIN` and then with it deletes its sign-ins.
