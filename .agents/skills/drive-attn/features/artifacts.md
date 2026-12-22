# Artifacts

An agent publishes a self-contained HTML file to the home and links to it from
an ask. The home keeps every version and serves each artifact on its own
isolated origin (at the home, proxied through outposts, or over the Home Gateway
on paired phones) so it cannot make external requests. Artifacts are on by
default behind `artifacts_enabled` in Settings → Agents and models → Session
defaults.

## Sub-features

- `artifact-publish`: bundle a file's relative assets into one self-contained HTML artifact and publish it or a new version, warning on oversized files or unbundled embeds.
- `artifact-list`, `artifact-show`: list a profile's artifacts with sizes and inspect one artifact's versions, even while `artifacts_enabled` is off so bytes can be reclaimed.
- `artifact-withdraw`: withdraw an artifact and delete its stored versions (by the publisher, the owner seed's tender, or the user).
- `artifact-phone`: open an ask's artifact full screen on a paired phone pinned to its opened version, with live new-version prompts, a key row, and an Answer sheet.
- `artifact-host`: serve each artifact's latest and historical versions and stream version, live comment-receiver (named or unavailable), and withdrawal updates on its isolated origin.
- `artifact-page`: wrap an artifact in a browser page showing its name, version, new-version updates, live Comment availability, gathered comments, and withdrawal state.
- `artifact-comments`: pick elements in an artifact and type comments in attn's own box to send as one batch to the named receiver (owner seed's tender or publishing session).
- `artifact-answer`: let an artifact opened from an ask propose an answer to an ask question in the Mac app or on a phone without overwriting the user's own entry.
- `artifact-seen`: record each ask artifact the user opened in the Mac app or on a phone, and the last version viewed, in the submitted answer.
- `artifact-tile`: open an artifact in a desktop tile beside the terminal, document or seed whose link was clicked, with the version strip and comments of the Asks panel tab; it pops out and comes back after a relaunch.

## How to get to it

### People

- Opening from an ask: pressing an `attn://artifact/<id>` link in an ask opens an artifact tab in the Mac app's Asks panel (`native/crates/attn-app/src/artifact/mod.rs`), opens the artifact's page (`http://attn.<id>.localhost:<daemon port>/`) in the default browser on Linux or on ⌘-click in the Mac app (`internal/daemon/artifact_page.go`), or opens it full screen on a paired phone (`mobile/app/src/ArtifactScreen.ts`). With `artifacts_enabled` off, the app directs you to Settings → Agents and models → Session defaults.
- Opening in a tile: ⌘-click on an `attn://artifact/<id>` link in a desktop terminal, or a click on one in a markdown, review or seed tile, docks the artifact tile to its right, one tile per artifact on a desktop; a link in an ask's own terminal opens the Asks panel tab instead, and without a web engine (Linux) the tile offers "Open in browser" (`native/crates/attn-app/src/artifact/tile.rs`, `internal/daemon/desktop_tiles.go`).
- Direct browser view: `http://<id>.localhost:<daemon port>/` on the home or an outpost serves the artifact alone (`internal/daemon/artifacts.go`).
- Commenting: in the Mac app, the tab's bar names who receives comments ("Comments go to `<name>`", or disables Comment beside "Nobody receives comments: `<why>`"), and its Comment button or ⌥⌘/ toggles comment mode (Enter or Add gathers a comment, Shift-Enter adds a line, Escape leaves; `native/crates/attn-app/src/artifact/bar.rs`, `artifact/comments.rs`); on the browser page, Comment stays visible only while someone receives comments, with Add/Enter, Shift-Enter, Cancel, Escape, and Send (`internal/daemon/artifact_page/`); on a paired phone, tap Comment on the artifact screen (`internal/daemon/home_gateway_artifacts.go`).
- A newer version: the tab's bar offers "New version `<n>`" with the pull-request refresh key (⌘R, `session.refreshPrs`).
- Their own shell: `attn artifact` verbs below; `artifacts_enabled` in Settings → Agents and models → Session defaults ([settings.md](settings.md)).

### Agents

- `attn artifact`: `publish <file> [--name] [--states a,b] [--width <px>]`, `list`, `show <name|id>`, `withdraw <name|id>`, and the `/mcp` tools `artifact_publish`, `artifact_list`, `artifact_show`, and `artifact_withdraw` (`internal/catalog/content/artifact.yaml`, `cli/attn/src/commands/artifact`).
- Page API: an artifact opened from an ask in the Mac app or on a phone proposes an answer via `window.attn.answer({question, choice})` or `{question, text}` (`native/crates/attn-app/src/asks/proposals.rs`).
- Prompts: `attn skill --reference artifacts` (`internal/prompts/content/skills/attn/references/artifacts.md`), session map (`internal/prompts/content/session/attn-map/artifact.md`), the answer's artifact lines (`internal/prompts/content/ask/artifacts-seen.md`, `entry-artifact.md`), ask rules (`internal/prompts/content/ask/visuals-artifact.md`), `attn ask --help`, and the view guide (`internal/viewlang/catalog/reference.go`).

### Triggers

- Each new version or withdrawal emits `artifact.changed` (`internal/daemon/artifacts.go`).

## Driving it

Preconditions: a named instance (`make install INSTANCE=<name>`) and an agent session to publish from, since an artifact belongs to the seed the session tends or to the session.

1. From the agent's session, `attn artifact publish page.html --states a,b` prints the name, the address `attn://artifact/<id>`, the version and the size.
2. `curl -sI -H "Host: <id>.localhost:<port>" http://127.0.0.1:<port>/` answers 200 with `Content-Security-Policy: default-src data: blob: 'unsafe-inline' 'unsafe-eval'; form-action 'none'; base-uri 'none'`.
3. Publishing the same file again prints `unchanged`; changing it and publishing prints version 2, and a held `curl -N .../events` prints `event: version` with `data: 2`. The same held stream opens with `event: receiver` and `data: {"to":"<session name>"}`; `attn session rename` or closing the session prints the new name or `{"none":"the session that published it has ended"}` on it.
4. On Linux, launch the app with a `PATH` whose `xdg-open` starts a browser on the app's display, have the agent open an ask that links `attn://artifact/<id>`, and press the link (`bridge press '{"target":{"role":"link","name":"<label>"}}'`): the browser opens `http://attn.<id>.localhost:<port>/`. The browser is outside the bridge, so drive it with `xdotool`, which gives real keys, the only kind that shows whether the artifact took the keyboard. Click Comment, click an element, type words (Shift-Enter for a second line) and press Enter: the page lists "On “<element>”: <words>" with Remove. Click another element, type, and press the box's "Send 2 comments": the page says "Sent 2 comments." and `./attn agent peek <session>` shows "The user commented on artifact <name> (version <n>), seen in a <w>×<h> window:" with both comments.
5. `attn artifact withdraw <name>` makes both addresses answer 410, and an open page says "This artifact was withdrawn."
6. To check the page's guards against a hostile artifact in headless Chromium, run `pnpm --dir internal/daemon/testdata/artifact-browser install` and `pnpm --dir internal/daemon/testdata/artifact-browser exec playwright install chromium`, then `ATTN_TEST_CHROMIUM=1 ./scripts/test-go.sh --packages -count=1 -v -run 'Chromium|TheArtifactsBrowserPage' ./internal/daemon`, which also checks that an open page hides Comment once nobody receives comments. Without `ATTN_TEST_CHROMIUM` the test skips. CI's Daemon (1) job sets it.

## Contexts

- **Outposts**: the home serves each artifact and an outpost proxies it.
- **Profiles**: an artifact and its list belong to one profile.
- **Linux**: the app has no web engine there, so a tile offers "Open in browser".

## Tests

- Wire: `internal/daemon/artifacts_wire_test.go`, `internal/daemon/home_gateway_artifacts_wire_test.go`, `internal/daemon/artifact_comments_wire_test.go`, `internal/daemon/ask_artifact_answers_wire_test.go`, `internal/daemon/artifact_browser_wire_test.go`, `internal/daemon/artifact_tile_wire_test.go`, `native/crates/attn-app/tests/wire/artifacts.rs`, `native/crates/attn-app/tests/wire/artifact_tile.rs`.
- Stack: `internal/daemon/artifacts_outpost_stack_test.go`.
- Kernel: `internal/artifactsnap/artifactsnap_test.go`, `mobile/app/src/Artifacts.play.test.ts`, `mobile/app/src/artifactPage.test.ts`.

## Gotchas

- CI runs only the hostile-artifact Chromium test. The test that hides Comment runs only with its recipe's command, and the rest of the browser page is driven by hand.
