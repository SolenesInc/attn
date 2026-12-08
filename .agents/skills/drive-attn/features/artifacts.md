# Artifacts

An agent publishes one self-contained HTML file to the home, and an ask links to
it. The home keeps every version. Each artifact has its own web origin,
`<id>.localhost` on the daemon's port, where the id starts `art-`, under a policy that blocks every
request off the artifact. An outpost's daemon answers the same address by
fetching from the home over the bridge and keeps no copy. Off by default behind
`artifacts_enabled`.

## Sub-features

- `artifact-publish`: fold a file's relative images, stylesheets, scripts, audio and video into one file and publish it, or a new version of it. The same bytes add nothing. A publish with no states or width keeps the last version's. Above 12 MiB is refused, above 2 MiB warns.
- `artifact-list`, `artifact-show`: the profile's artifacts with their sizes; one artifact with its versions. Both, and withdraw, work with the setting off, so the user can reclaim the bytes.
- `artifact-withdraw`: the publisher, the tender of the owner seed or the user withdraws an artifact and its bytes.
- `artifact-phone`: from api 18, a link to an artifact in an ask opens it full screen on a paired phone. The phone reads the latest version in 40 KiB `artifact_get` chunks, 16 in flight, and keeps that version: while it holds the artifact open (`artifact_open` until `artifact_close` or the connection ends) the home sends `artifact_changed` on each new version and on withdraw, and a newer one shows "New version <n>", which loads it and keeps the link's state. The page loads at `https://<id>/` with the policy the home sends as a meta tag and a viewport of the design width. A key row sends ←↑↓→, Space, Enter and Esc to the page, and Answer opens the ask's questions over it. Above 12 MiB, on a load failure, with the setting off or for an artifact of another profile the screen shows why instead of a page.
- `artifact-host`: `/` serves the latest version, `/v/<n>` version n, `/events` an event stream with one `version` event per new version and `withdrawn` at the end.

## How to get to it

### Agents

- `attn artifact publish <file> [--name] [--states a,b] [--width <px>]`, `attn artifact list`, `attn artifact show <name|id>`, `attn artifact withdraw <name|id>`, and the tools `artifact_publish`, `artifact_list`, `artifact_show` and `artifact_withdraw` over `/mcp` (`internal/catalog/content/artifact.yaml`, `internal/daemon/artifacts.go`, `internal/artifactsnap`, `cli/attn/src/commands/artifact`).

### People

- A browser at `http://<id>.localhost:<daemon port>/` on the home or an outpost.
- On a paired phone, a link to `attn://artifact/<id>` in an ask (`mobile/app/src/ArtifactScreen.ts`, `internal/daemon/home_gateway_artifacts.go`).

### Triggers

- `artifact.changed` (subject: artifact id; payload: version, withdrawn) on each new version and on withdraw.

## Driving it

Preconditions: a named instance (`make install INSTANCE=<name>`), `./attn settings set artifacts_enabled true`, and an agent session to publish from, since an artifact belongs to the seed the session tends or to the session.

1. From the agent's session, `attn artifact publish page.html --states a,b` prints the name, the address `attn://artifact/<id>`, the version and the size.
2. `curl -sI -H "Host: <id>.localhost:<port>" http://127.0.0.1:<port>/` answers 200 with `Content-Security-Policy: default-src data: blob: 'unsafe-inline' 'unsafe-eval'; form-action 'none'; base-uri 'none'`.
3. Publishing the same file again prints `unchanged`; changing it and publishing prints version 2, and a held `curl -N .../events` prints `event: version` with `data: 2`.
4. `attn artifact withdraw <name>` makes the address answer 410.

Tests: `internal/daemon/artifacts_wire_test.go`, `internal/daemon/home_gateway_artifacts_wire_test.go`, `mobile/app/src/Artifacts.play.test.ts`, `internal/daemon/artifacts_outpost_stack_test.go`, `internal/artifactsnap/artifactsnap_test.go`.
