# In-app browser

The in-app browser is a tile that shows a web page beside your agents, and both you and your agents can open and drive the tile. An agent opens a page next to its own tile, reads the page as a structured snapshot, clicks, types, and saves screenshots and PDFs while you watch the same page. When a site asks for a sign-in, you sign in inside the tile yourself, and the sign-in survives restarts. Only the macOS app shows pages.

- **People:**
  - `browser.openTile` and the palette command "Open the browser" go to the address field of the current desktop's browser tile, and create the tile when the desktop has none.
  - ⇧⌘-click on a web link in attn opens that link in the browser tile, and "Open in browser tile" in the link's menu does the same ([markdown.md](markdown.md), [terminals.md](terminals.md)). A module can open a link in the browser tile too ([modules.md](modules.md)).
  - The tile's header holds the address field and buttons for back, forward, reload, favorite, pin, find, new tab, and pop-out. When the header is too narrow for all of them, it leaves out DevTools first, then find, pin, and favorite.
  - The sidebar has a row for each browser tile. When a tile has more than one tab, the sidebar lists a row for each tab underneath ([sidebar.md](sidebar.md)).
  - `browser.newTab` and `browser.find` need keyboard focus in a browser tile. `browser.previousTab`, `browser.nextTab`, and `browser.togglePin` also work while another tile on the desktop has keyboard focus.
  - **Settings → Experimental** has the "Chromium browser tiles" switch. Below that switch, Settings shows the engine's state and the browser history. While tiles run on Chromium with the switch on, Settings also shows the choices for camera and microphone, Chrome extensions, and **Import from Chrome**.
  - In their own shell, people run the same commands as agents. Without `--session`, a command acts on the current desktop of the most recently used profile.
- **Agents:**
  - Agents run `attn browser` to open a page and act on that page. An agent's script has the same functions as `attn browser`, except `browser_wait`.
  - `attn skill --reference browser` is the reference agents read for the in-app browser.
  - Agents have no way to add an extension, import from Chrome, answer a camera or microphone question, or read or cancel a download.
- **Triggers:** None.

## Differs

- **Linux:** the Linux app draws the browser tile, its tabs, and its address field, but shows no page. `browser.openTile` does nothing on Linux. `attn browser open` places the tile, and every other browser command fails unless a macOS app is connected to the same daemon.
- **Outposts:** an agent on an outpost cannot run `attn browser`. Because pages load in the app on the user's machine, `localhost` in an address refers to the user's machine.
- **Profiles:** each profile keeps its own sign-ins, history, favorites, and extensions. If a command targets a browser tile in a profile that the window is not showing, the command fails with "is not loaded" until the user opens that desktop once, unless an agent used the page before.
- **Which pages stay loaded:** attn keeps pages loaded for the current desktop, the previous desktop, and popped-out tiles. attn also keeps up to eight other pages that agents used, each for eight hours after its last use. When attn has unloaded an agent's page, what was typed in the page is lost. The agent's next command other than `open` fails once with the reason, and the command after that runs on the reloaded page.
- **Pinned tabs:** a pinned tab keeps its page. Links and an agent's `open` command go to an unpinned tab first, otherwise to an empty tab, and add a new tab only when there is neither. When an empty tab is on screen, a link that the user opens loads there. Agents' commands act on the unpinned tab even while the pinned tab is on screen. While every tab with a page is pinned, only `open` and the commands that read the page work, and the other commands fail with "the browser tab is pinned".
- **An empty tab:** a new tab without an address lives only in the app. An empty tab has no row in the sidebar, a restart drops the tab, and agents keep acting on the tab behind it.
- **Closing:** `session.close` closes the shown tab when the tile has more than one tab, and closes the tile otherwise. `session.close` leaves a pinned tab open, and a notice says so.
- **Names:** a person can rename a pinned tab or a favorite from its right-click menu. A tab loses that name when unpinned.
- **Pages out of sight:** a page that the user cannot see draws nothing. For a screenshot or a PDF of a page out of sight, attn lets the page draw for up to two seconds first without showing the page. A dialog waits for the agent (`get_alert_text`, `accept_alert`) when an agent's command raises it, or when an agent's page is out of sight. A dialog that no command raised is dismissed when the page shows again.
- **WebKit and Chromium:** browser tiles run on WebKit unless `browser_chromium_enabled` is on, and a change to that setting takes effect when attn next starts. Because each engine keeps its own sign-ins, the user looks signed out after changing engines. When Chromium cannot start, browser tiles run on WebKit, and a line above each page says why.
- **Only on Chromium:** `browser.devTools`, downloads to `~/Downloads`, the camera and microphone question, extensions, **Import from Chrome**, and the history behind the address field's suggestions work only on Chromium. On WebKit, the address field suggests only favorites and pinned tabs.
- **Agents' input:** on Chromium, a page treats an agent's clicks and keys as a person's, and a click on a covered element is refused with "element click intercepted". On WebKit, an agent's events are untrusted, so a page that checks `isTrusted` ignores those events, and a click on a covered element still reaches that element.
- **History:** attn records only pages that the user opened or clicked to. A page that loads after an agent opened or acted on its tab stays out of history, even if the user then clicks in the page. Where the user goes from that page is recorded.
- **Keyboard:** while a page has keyboard focus, attn keeps most keys that move between tiles, tabs, and desktops. The page keeps the editing keys, `ui.actionMenu`, `terminal.splitVertical`, `terminal.toggleZoom`, `session.prev`, `session.next`, and `session.toggleSidebar`. `session.refreshPRs` reloads the page, `session.historyBack` and `session.historyForward` step back and forward in the page's history, and the font size actions zoom the page. The page gets the find key first, and attn's find bar opens only when the page does not handle the key.
- **Overlays:** attn hides the page while the palette, a dialog, a menu, a callout, or a drag is over the window, because macOS draws a browser page above everything else in the window.

## Traps

- **What the checks prove:** on Linux, the checks start a stand-in for the app that loads pages in headless Chromium with attn's own page script. Those checks prove the commands, the daemon, and the page script, but not the macOS app's own pages. Any check whose title starts with "On Linux" fails on a Mac.
- The checks need Node and the Chromium that [artifacts.md](artifacts.md) says how to install.
- Both `open` and a click on a link answer before the new page has loaded. Before you read the page, run `attn browser wait` for something that only the new page shows. Because a wait for text can match the page's `<title>`, wait for text that appears only in the body.
- An element reference is valid for only one page load. Find the element again after a reload or a navigation.
- If you move a browser tile to a desktop that already has a browser tile, agents' commands still act on the tile that was there first. Only `--tile`, which needs `tile_calls_enabled`, reaches the moved tile. When the first tile closes, agents' commands say that no browser tile is open.
- Neither `bridge shot` nor `scripts/vm shot` captures the browser page, and the page is not in the accessibility tree. Read the page with `attn browser snapshot`, and capture an image of the page with `scripts/vm record` or with `screencapture` in the VM.
- `bridge key` does not reach the browser page, so any check of which keys the page gets needs system input.
- **Known fault:** on a page in Chromium, `attn browser back` can fail with "Inspected target navigated or closed" even though the page went back. For that reason, the checks read the page's address after `back` and `forward` instead of the exit code.
- **Known fault on Linux:** after someone types an address in the browser tile, the address field keeps showing that address even when an agent opens another page. Read the tile's address with `wsctl list`. A relaunch corrects the field.

## By hand

These steps need a macOS VM ([macOS VM](../../../../docs/internal/macos-vm.md)), and the steps that say so need Chromium tiles. Serve every page from a local server.

- **Open a tile:** press `browser.openTile` on a desktop without a browser tile. An empty browser tile docks to the right of the active tile with keyboard focus in its address field. Go to a terminal and press `browser.openTile` again: no second tile docks, and the address is selected. The palette command does the same, and when the browser tile is popped out, `browser.openTile` brings the tile's window forward.
- **Links:** in a browser page, ⌘-click a link. The current page stays shown, and a tab opens behind it. ⇧⌘-click a link in a browser page, and the link opens in the default browser. In a terminal and in a document, ⇧⌘-click a web link, and the browser tile shows the page.
- **Back and forward:** follow a link in a new browser tile. The back button becomes enabled, and pressing back enables forward. ⌘-click forward, and that page opens in a tab behind the current tab.
- **Tabs and a restart:** open three tabs, show the second tab, and relaunch the app. The same tabs return in the same order with the second tab shown, and an empty tab is gone.
- **Pinned tabs, favorites, and names:** pin the only tab, then run `attn browser open`. The new page opens in a second tab, and pressing `session.close` on the pinned tab closes nothing. Rename the pinned tab and star a page. The favorites bar shows on a browser tile on another desktop too, and both names remain after a relaunch.
- **Find:** use system input to press the find key in a long page. The find bar counts and marks the matches. On a page that handles the find key itself, the find bar stays closed.
- **Pages that stay loaded:** have agents type in browser pages on eleven desktops, one after another. A command on the page that went unused longest fails once with "attn unloaded the browser tile's page to free memory", while every other page still holds what its agent typed.
- **A page out of sight:** serve a page that fades from red to blue when a script changes the page. Go to another desktop, change the page with `attn browser command execute_script`, and take a screenshot. The screenshot is blue, and the desktop on screen stays the same.
- **The Chromium switch:** turn on the "Chromium browser tiles" switch. The line under the switch says that browser tiles run on Chromium when attn next starts, and after a relaunch that line says that browser tiles run on Chromium. Within two seconds after `app.quit`, no `attn-app Helper` process remains.
- **DevTools (Chromium):** `browser.devTools` opens a window titled with the page's address. The window follows the shown tab and closes when the tile closes.
- **Downloads (Chromium):** click a link to a file. The file arrives in `~/Downloads`, and a strip under the page offers to open the file. If you close the tile while a slow download is running, a notice says that the download continues.
- **Camera and microphone (Chromium):** start the app from the instance shell with `ATTN_TEST_CAPTURE=fake`, which gives Chromium a made-up camera, and click a button that calls `getUserMedia`. The question names the site, and a press during its first half second does nothing. After you choose Allow, the page gets the device, a strip under the page says so, and attn does not ask about the same site again.
- **Extensions (Chromium):** because adding an extension downloads it from Google's Web Store, that step needs the user's consent. An added extension runs from the next start of attn, and only if attn stayed open for ten seconds after the extension was added.
- **Import from Chrome (Chromium):** a named instance reads only `<data-dir>/test-chrome` and the Keychain entry `attn-<name> Test Chrome`, so put a copy of a made-up Chrome profile in `<data-dir>/test-chrome`. After the import, the sites you pick are signed in and the other sites are not.
- **Chromium's Keychain entry:** the instance shell sets `ATTN_TEST_KEYCHAIN=none`, which keeps the app away from the Keychain. To see macOS ask for Keychain access, use a VM of your own (`scripts/macvm up --alone`) and the app that `scripts/vm up` starts. After you choose Deny, browser tiles run on WebKit and say why. Once you choose Always Allow, the sign-ins are there again. Starting a named instance once without `ATTN_TEST_KEYCHAIN` and then with it deletes its sign-ins.
