# Artifacts

An agent publishes one HTML file as an artifact so that the user can try a web page or prototype on any of their machines, even after the agent's session ends. The home keeps every version and serves each artifact at its own address, where a content policy stops the page from fetching or loading anything from the network. The user can pick elements on the artifact and send comments to the agent. The setting `artifacts_enabled` turns artifacts on or off and is on by default.

- **People:** people open an artifact from its `attn://artifact/<id>` link. A link can end in a state, such as `#paid`.
  - Artifact links work in an [ask](asks.md), in a document, and in a terminal. In a terminal, opening a link needs the modifier for links. On a Mac, a link in an ask opens a tab in the Asks panel, while other links dock an artifact tile beside the tile that holds the link. In an ask or a document, ⌘-click opens the default browser instead. On Linux, every link opens attn's page in the default browser.
  - attn's page is `http://attn.<id>.localhost:<port>/`. Its bar shows the artifact's name, the version, "Comment", and a button for a newer version. The address without `attn.` serves the artifact alone. With `/v/<n>` at the end, that address serves an earlier version.
  - The `artifacts_enabled` switch is under **Settings → Agents and models → Session defaults**.
  - In their own shell, people can list, show, and withdraw artifacts, but `attn artifact publish` in a shell needs `--session`.
- **Agents:** agents run `attn artifact` or call the tools `artifact_publish`, `artifact_list`, `artifact_show`, and `artifact_withdraw`. `attn skill --reference artifacts` teaches agents how to prepare the page, link its states in an ask, and let the page propose an answer.
- **Triggers:** attn emits `artifact.changed` for each new version and each withdrawal. Comments reach the agent as one message ([inbox.md](inbox.md)).

## Differs

- **Owner:** an artifact belongs to the seed that the publishing session was delegated and still tends, or else to the one seed that it tends. A session that tends no seed owns the artifact itself, and so does a session that tends several seeds and was delegated none of them. Publishing under the same name from the same owner adds a version, while another owner that uses the same name gets a separate artifact.
- **Comments:** comments go to the tender of the owning seed. If there is no such tender, comments go to the session that published the latest version while that session runs. When nobody would receive comments, attn's page hides "Comment", and the Mac app disables "Comment" and says why.
- **Withdrawing:** a session can withdraw an artifact that it published or whose seed it tends. A person's own shell can withdraw any artifact in the profile by id.
- **Turned off:** when `artifacts_enabled` is off, attn refuses publishing, artifact addresses answer 404, and artifact links in the app show a notice. Listing, showing, and withdrawing still work so that the user can free the space.
- **Profiles:** an artifact belongs to the profile of the session that published it. An agent in another profile cannot list, show, or withdraw that artifact, but the artifact's own address does not require a profile.
- **Platforms:** the Linux app has no web engine, so an artifact tile docked on a Mac shows "Artifacts open in your browser on this platform" on Linux, with a button that opens the browser. Artifacts in the browser have no `window.attn`, so they cannot propose an answer. An answer sent from Linux also does not say which artifacts the user opened.
- **Outposts:** an agent on an [outpost](outposts.md) publishes to the home, and the outpost's own port forwards artifact requests to the home. While the home is unreachable, artifact addresses on the outpost answer 502.

## Traps

- Publishing the same bytes again adds no version, and attn ignores new `--states` and `--width` values. Change the file to change those values.
- An open artifact stays on the version that it was opened with. To check a new version, press the button that offers the new version or load the address again.
- The checks for attn's page start a headless Chromium. They use the Chromium that Playwright keeps in its cache folder, or else `chromium` or `google-chrome` from `PATH`. To install Chromium, run `pnpm --dir internal/daemon/testdata/artifact-browser install` and `pnpm --dir internal/daemon/testdata/artifact-browser exec playwright install chromium`.
- On Linux, the app opens links with the `xdg-open` from the `PATH` it was launched with. The checks put a stand-in `xdg-open` on `PATH` that writes the address to a file, and launch the app again.
- `curl` does not resolve `<id>.localhost` on every machine, so pass `--resolve "<id>.localhost:<port>:127.0.0.1"`.
- The headless browser presses real keys, and those key presses show whether the artifact took the keyboard from a comment. A script that sets a field's value does not show whether the artifact took the keyboard.

## By hand

The first four checks need a Mac, because only the Mac app draws artifacts. Drive the Mac app in a headless VM (`scripts/vm`).

- **A tab in the Asks panel:** press an artifact's link in an ask. The artifact opens in a tab whose bar shows "Comments go to <name>". Close the publishing session, and the bar says "Nobody receives comments: the session that published it has ended". You can also use the link's menu to open the artifact in the browser instead.
- **A tile:** ⌘-click an artifact's link in a terminal. The artifact tile docks to the right of the terminal, and opening a second link to the same artifact changes that tile's state instead of docking another tile. You can pop the tile out into its own window, and the tile comes back after a relaunch.
- **Comments and a new version:** `notebook.comment` turns element picking on and off in both the tab and the tile. Publish the artifact again, and the bar offers "New version 2", which `session.refreshPRs` also loads.
- **An answer from the artifact:** open an ask with a link to a page that calls `window.attn.answer({question, choice})`, and run that call in the page. The call fills a blank answer. If the user has already answered, the call waits as a proposal and leaves the user's answer alone. After Send, the answer delivered to the agent names the artifact and its version, and lists each artifact of the ask that the user opened.
- **A phone:** pair a phone or an emulator ([phones.md](phones.md)) and tap an artifact's link in an ask. The artifact opens full screen with a row of keys, "Comment", and an Answer sheet. Publish the artifact again. The phone offers the new version and keeps the old version until the user takes the new one.
- **An outpost:** publish an artifact from an agent on an outpost, and request the artifact's address on the outpost's port. The outpost answers with the home's bytes. Stop the home's daemon, and the outpost answers 502 with "the home is unreachable, and artifacts are kept there".
- **An artifact that tries to break out:** `ATTN_TEST_CHROMIUM=1 ./scripts/test-go.sh --packages -count=1 -v -run 'Chromium|TheArtifactsBrowserPage' ./internal/daemon` runs a hostile page against more guards than the check here does. Without that variable, the tests are skipped.
