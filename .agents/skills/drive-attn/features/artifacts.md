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
- `artifact-host`: `/` serves the latest version, `/v/<n>` version n, `/events` an event stream with one `version` event per new version, each after a `receiver` event that says whether comments have a receiver, and `withdrawn` at the end.
- `artifact-comments`: the user picks an element in an artifact and types words for it in a box attn draws, never in the artifact. Send gives the batch, each comment with the version it was picked on, to the tender of the owner seed, else to the session that published the latest version, as one typed message. In comment mode no click or tap reaches the artifact: one on another element moves the comment being written there, and leaving comment mode drops it. With neither, no client offers comment mode and the home refuses. On the phone from api 19.
- `artifact-answer`: a page opened from an ask calls `window.attn.answer({question, choice})` or `{question, text}`, with a question's key, to propose an answer; the promise settles once attn shows it, or rejects with why for a question, choice or text the ask cannot take, or a page not opened from an open ask with questions. In the Mac app it fills the question beside the artifact when the user left it empty, marked "Proposed by the page"; on the phone a chip "Proposed answer: <label> ›" shows, and only the user's tap on it opens the answer sheet filled in. Beside the user's own answer it waits as "The page proposes …: take it". Nothing is sent until the user sends, and an answer sent as the page proposed it tells the agent the artifact and version. Not in the default browser, which has no `window.attn`. On the phone from api 20.

## How to get to it
- A pressed `attn://artifact/<id>` link in an ask opens in the Asks panel as an artifact tab, or in the default browser; with `artifacts_enabled` off the app says to turn it on in Settings › Experimental (`native/crates/attn-app/src/asks/artifacts.rs`, test `native/crates/attn-app/tests/wire/artifacts.rs`).

### Agents

- `attn artifact publish <file> [--name] [--states a,b] [--width <px>]`, `attn artifact list`, `attn artifact show <name|id>`, `attn artifact withdraw <name|id>`, and the tools `artifact_publish`, `artifact_list`, `artifact_show` and `artifact_withdraw` over `/mcp` (`internal/catalog/content/artifact.yaml`, `internal/daemon/artifacts.go`, `internal/artifactsnap`, `cli/attn/src/commands/artifact`).
- Prompts: `attn skill --reference artifacts`, generated from `internal/catalog/content/artifact.yaml` into `internal/prompts/content/skills/attn/references/artifacts.md`. While the setting is on, the MCP instructions carry the artifact lead and row, a CLI session's map carries its row (`internal/prompts/content/session/attn-map/artifact.md`), and the ask rules carry the artifact bullet (`internal/prompts/content/ask/visuals-artifact.md`). The ask reference and `attn ask --help` always carry that bullet. The view guide says when an artifact is the choice over a scripted view (`internal/viewlang/catalog/reference.go`).

### People

- A browser at `http://<id>.localhost:<daemon port>/` on the home or an outpost.
- On a paired phone, a link to `attn://artifact/<id>` in an ask (`mobile/app/src/ArtifactScreen.ts`, `internal/daemon/home_gateway_artifacts.go`); Comment on the artifact screen turns comment mode on.
- In the Mac app, a link in an ask opens the artifact in a tab of the Asks panel (`native/crates/attn-app/src/asks/artifacts.rs`); the tab's Comment button or ⌥⌘/ turns comment mode on and off, and Escape leaves it (`asks/comments.rs`, `browser/mac/pick.js`, `internal/daemon/artifact_comments.go`).
- A proposed answer shows on the ask's question beside the artifact in the Mac app (`asks/proposals.rs`, `browser/mac/answer.js`) and as a chip on the phone's artifact screen (`mobile/app/src/artifactPage.ts`, `ArtifactScreen.ts`); the agent reads it in the answer (`internal/ask/answer.go`).

### Triggers

- `artifact.changed` (subject: artifact id; payload: version, withdrawn) on each new version and on withdraw.

## Driving it

Preconditions: a named instance (`make install INSTANCE=<name>`), `./attn settings set artifacts_enabled true`, and an agent session to publish from, since an artifact belongs to the seed the session tends or to the session.

1. From the agent's session, `attn artifact publish page.html --states a,b` prints the name, the address `attn://artifact/<id>`, the version and the size.
2. `curl -sI -H "Host: <id>.localhost:<port>" http://127.0.0.1:<port>/` answers 200 with `Content-Security-Policy: default-src data: blob: 'unsafe-inline' 'unsafe-eval'; form-action 'none'; base-uri 'none'`.
3. Publishing the same file again prints `unchanged`; changing it and publishing prints version 2, and a held `curl -N .../events` prints `event: version` with `data: 2`.
4. `attn artifact withdraw <name>` makes the address answer 410.

Tests: `internal/daemon/artifacts_wire_test.go`, `internal/daemon/home_gateway_artifacts_wire_test.go`, `internal/daemon/artifact_comments_wire_test.go`, `internal/daemon/ask_artifact_answers_wire_test.go`, `native/crates/attn-app/tests/wire/artifacts.rs`, `mobile/app/src/Artifacts.play.test.ts`, `mobile/app/src/artifactPage.test.ts`, `internal/daemon/artifacts_outpost_stack_test.go`, `internal/artifactsnap/artifactsnap_test.go`.
