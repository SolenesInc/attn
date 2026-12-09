# Artifacts

An agent publishes one self-contained HTML file to the home, and an ask links to
it. The home keeps every version. Each artifact has its own web origin,
`<id>.localhost` on the daemon's port, where the id starts `art-`, under a policy that blocks every
request off the artifact. An outpost's daemon answers the same address by
fetching from the home over the bridge and keeps no copy. A paired phone loads the bytes over the Home Gateway at `https://<id>/`, a host with no parent domain, under the same policy. Off by default behind
`artifacts_enabled`.

## Sub-features

- `artifact-publish`: fold a file's relative images, stylesheets, scripts, audio and video into one file and publish it, or a new version of it. The same bytes add nothing. A publish with no states or width keeps the last version's. Above 12 MiB is refused, above 2 MiB warns. It prints a local `url` to look at it on the publishing machine, and warns about a relative iframe, frame, object or embed, which is not folded in and shows empty, and when `--states` are given to a page that never reads `location.hash`.
- `artifact-list`, `artifact-show`: the profile's artifacts with their sizes; one artifact with its versions. Both, and withdraw, work with the setting off, so the user can reclaim the bytes.
- `artifact-withdraw`: the publisher, the tender of the owner seed or the user withdraws an artifact and its bytes.
- `artifact-phone`: from api 18, a link to an artifact in an ask opens it full screen on a paired phone, pinned to the version it opened. While it is open, a newer version shows "New version <n>", which loads it and keeps the link's state, and a withdraw says so. A key row sends keys to the page, and Answer opens the ask's questions over it. A page too large for the phone, a failed or dropped load, the setting off, or an artifact of another profile shows why, with Retry.
- `artifact-host`: `/` serves the latest version, `/v/<n>` version n, `/pick/<n>` version n with the pick layer for the artifact's page, `/events` an event stream that opens with the artifact's `name`, then sends one `version` event per new version, each after a `receiver` event that says whether comments have a receiver, and `withdrawn` at the end.
- `artifact-page`: the daemon's page for a browser, at `http://attn.<id>.localhost:<daemon port>/`, the same site as the artifact so the artifact keeps its storage. It frames `/pick/<n>` of the artifact's own address, pinned to the version it opened, in a sandbox that lets the artifact neither open a window nor replace the page, and keeps a link's state. It shows the name and version, "New version <n>", Comment while comments have a receiver, the gathered comments over the bottom of the artifact, and that the artifact was withdrawn. Its policy lets it frame only the artifact and be framed by nothing. `POST /comment` takes a batch only with the page's own `Origin`. On an outpost the daemon relays the page and its routes to the home.
- `artifact-comments`: the user picks an element in an artifact and types words for it. Send gives the batch, each comment with the version it was picked on, to the tender of the owner seed, else to the session that published the latest version, as one typed message. With neither, no client offers comment mode and the home refuses. In comment mode no click or tap reaches the artifact. In the Mac app and on the phone (from api 19) the words are typed in a box attn draws, never in the artifact: a click on another element moves the comment being written there, Send takes it with those gathered once it has words, and leaving comment mode drops it. On the artifact's page in a browser, a cover over the artifact takes the click and asks the pick layer which element is under it, and each click opens the browser's own prompt for the words, which a framed artifact cannot read: Cancel leaves comment mode with the gathered comments kept, and OK with no words adds nothing. When the browser answers the prompt without showing it (Firefox, after the user ticks "Prevent this page from creating additional dialogs"), the page says so and links a new tab, which shows it again.
- `artifact-answer`: a page opened from an ask proposes an answer to one of its questions with `window.attn.answer({question, choice})` or `{question, text}`. The promise settles once attn shows the proposal, or rejects with why when the ask cannot take it there. A proposal belongs to the document that made it: its artifact and the version that document loaded. In the Mac app it fills a question the user has not touched, or one still holding the page's earlier proposal, marked as the page's; otherwise it waits beside the user's answer while its page shows, and taking it keeps the user's answer to restore. On the phone it shows as a chip until that page reloads, and only the user's tap opens the answer sheet, filled in where nothing else is. An answer sent as the page proposed it, unchanged, tells the agent the artifact and version. Not in the default browser, which has no `window.attn`. On the phone from api 20.
- `artifact-seen`: an answer lists each artifact of the ask the user opened in the app they answered from, as a `- <name>: version <n>` line, at the version it last showed there when they sent. The list is kept after the Mac tab closes or the phone's artifact screen is left. An artifact they never opened there is not listed. It comes from the Mac app, and from the phone from api 21 (`artifacts_seen` on `ask_answer`). It does not come from the Linux app, which opens artifacts in the browser and does not know the version shown.

## How to get to it
- A pressed `attn://artifact/<id>` link in an ask opens in the Asks panel as an artifact tab, or the artifact's page in the default browser; with `artifacts_enabled` off the app says to turn it on in Settings › Experimental (`native/crates/attn-app/src/asks/artifacts.rs`, test `native/crates/attn-app/tests/wire/artifacts.rs`).

### Agents

- `attn artifact publish <file> [--name] [--states a,b] [--width <px>]`, `attn artifact list`, `attn artifact show <name|id>`, `attn artifact withdraw <name|id>`, and the tools `artifact_publish`, `artifact_list`, `artifact_show` and `artifact_withdraw` over `/mcp` (`internal/catalog/content/artifact.yaml`, `internal/daemon/artifacts.go`, `internal/artifactsnap`, `cli/attn/src/commands/artifact`).
- Prompts: `attn skill --reference artifacts`, generated from `internal/catalog/content/artifact.yaml` into `internal/prompts/content/skills/attn/references/artifacts.md`. While the setting is on, the MCP instructions carry the artifact lead and row, a CLI session's map carries its row (`internal/prompts/content/session/attn-map/artifact.md`), and the ask rules carry the artifact bullet (`internal/prompts/content/ask/visuals-artifact.md`). The ask reference and `attn ask --help` always carry that bullet. The view guide says when an artifact is the choice over a scripted view (`internal/viewlang/catalog/reference.go`).

### People

- A browser at `http://<id>.localhost:<daemon port>/` on the home or an outpost, for the artifact alone.
- In the Linux app, a link in an ask opens the artifact's page, `http://attn.<id>.localhost:<daemon port>/`, in the default browser, as ⌘-click does in the Mac app; its Comment button turns comment mode on and off, and Escape leaves it (`internal/daemon/artifact_page.go`, `internal/daemon/artifact_page/`).
- On a paired phone, a link to `attn://artifact/<id>` in an ask (`mobile/app/src/ArtifactScreen.ts`, `internal/daemon/home_gateway_artifacts.go`); Comment on the artifact screen turns comment mode on.
- In the Mac app, a link in an ask opens the artifact in a tab of the Asks panel (`native/crates/attn-app/src/asks/artifacts.rs`); the tab's Comment button or ⌥⌘/ turns comment mode on and off, and Escape leaves it (`asks/comments.rs`, `browser/mac/pick.js`, `internal/daemon/artifact_comments.go`).

### Triggers

- `artifact.changed` (subject: artifact id; payload: version, withdrawn) on each new version and on withdraw.

## Driving it

Preconditions: a named instance (`make install INSTANCE=<name>`), `./attn settings set artifacts_enabled true`, and an agent session to publish from, since an artifact belongs to the seed the session tends or to the session.

1. From the agent's session, `attn artifact publish page.html --states a,b` prints the name, the address `attn://artifact/<id>`, the version and the size.
2. `curl -sI -H "Host: <id>.localhost:<port>" http://127.0.0.1:<port>/` answers 200 with `Content-Security-Policy: default-src data: blob: 'unsafe-inline' 'unsafe-eval'; form-action 'none'; base-uri 'none'`.
3. Publishing the same file again prints `unchanged`; changing it and publishing prints version 2, and a held `curl -N .../events` prints `event: version` with `data: 2`.
4. On Linux, launch the app with a `PATH` whose `xdg-open` starts a browser on the app's display, have the agent open an ask that links `attn://artifact/<id>`, and press the link (`bridge press '{"target":{"role":"link","name":"<label>"}}'`): the browser opens `http://attn.<id>.localhost:<port>/`. The browser is outside the bridge, so drive it with `xdotool`, which the prompt needs anyway because it takes only real keys. Click Comment, click an element, type words and press Enter: the page lists "On “<element>”: <words>" with Remove. Click "Send 1 comment": the page says "Sent 1 comment." and `./attn agent peek <session>` shows "The user commented on artifact <name> (version <n>), seen in a <w>×<h> window:" with the comment.
5. `attn artifact withdraw <name>` makes both addresses answer 410, and an open page says "This artifact was withdrawn."

Tests: `internal/daemon/artifacts_wire_test.go`, `internal/daemon/home_gateway_artifacts_wire_test.go`, `internal/daemon/artifact_comments_wire_test.go`, `internal/daemon/ask_artifact_answers_wire_test.go`, `native/crates/attn-app/tests/wire/artifacts.rs`, `mobile/app/src/Artifacts.play.test.ts`, `mobile/app/src/artifactPage.test.ts`, `internal/daemon/artifacts_outpost_stack_test.go`, `internal/artifactsnap/artifactsnap_test.go`.
