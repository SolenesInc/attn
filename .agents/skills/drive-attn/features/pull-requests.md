# Pull requests

Pull requests linked to the sessions that opened them, watched until they are
ready. An agent records the pull request it opens, and attn shows it on the
agent's tile header and keeps its status fresh. An agent can also watch a pull
request so readiness, failed checks, and review feedback arrive in its inbox.
Separately, the home screen lists the user's own pull requests and review
requests from GitHub, with approve, merge, and mute.

## Sub-features

- `pr-record`: record the pull request a session opened (Claude Code and Codex also detect it automatically from `gh pr create`).
- `pr-forget`: remove a recorded pull request from a session.
- `pr-header`: show the session's recorded pull request on its tile header with live status and a details popover.
- `pr-refresh`: refresh recorded pull requests less often as they cool and stop once merged.
- `pr-watch`: watch a pull request in green, codex, or formal-review mode, delivering readiness and feedback updates as inbox notices.
- `pr-wait-ready`: block in the foreground until a pull request reaches its next actionable state, outside the daemon.
- `pr-list`: list the user's own pull requests and review requests polled from GitHub on the home screen.
- `pr-actions`: approve, merge, or mute a pull request, mute its author or repository, and unmute them in Settings.
- `pr-open`: open a pull request in a worktree session, reusing an existing worktree for that branch or cloning/fetching and checking it out during launch.
- `pr-guidance`: launch instructions telling agents whose harness cannot report pull requests to record them themselves.

## How to get to it

### People

- Shortcut (`native/crates/attn-app/src/keymap.rs`): ⌘R (`session.refreshPRs`) polls GitHub for the list now.
- Palette (`native/crates/attn-app/src/palette/commands.rs`): `show-pull-requests` ("Show pull requests") pins the active agent's pull request popover; `view-pull-requests` ("Show Pull requests in a tile") shows pull requests in a view tile while `surfaces_enabled` is on and `modules_enabled` is off ([home.md](home.md)); `module-tile-pull-requests/pull-requests` ("Show Pull requests in a tile") shows the built-in module screen while `modules_enabled` and `surfaces_enabled` are on ([modules.md](modules.md)).
- Home screen Pull Requests card (`home.prs`, `native/crates/attn-app/src/home/pull_requests.rs`, [home.md](home.md)):
  - Sections & polling: "Yours" (`home.prs.yours`), "Review requested" (`home.prs.review`) grouped by repository (`home.prs.repo.<repo>`, with `.fold` and `.mute`), refresh button `home.prs.refresh`, and rate-limit countdown `home.rate-limit`.
  - Per-row controls (`home.pr.<id>`): role `.role` ("Yours", "Review requested", or "Review requested by a bot"), GitHub link `.open` (marks visited; includes host when a repo spans hosts), marks `.updated`, `.approved`, `.queue`, and `.ci`, New worktree session `.new` with harness picker `.new.harness` (or `h` on a focused row, opening `harness-menu.<harness>`), Approve `.approve`, Merge `.merge` (confirming in `home.prs.merge-dialog`), Mute `.mute`, and Mute author `.mute-author`.
- Settings:
  - **Settings → Attention queue** (`native/crates/attn-app/src/settings/hygiene.rs`): Muted Repositories (`settings.muted.repo.<name>`) and Muted Authors (`settings.muted.author.<name>`), each with Unmute (`settings.unmute.<kind>.<name>`).
  - **Settings → Files and locations**: Projects Directory where "New worktree session" looks for repositories.
  - **Settings → Agents and models** (`native/crates/attn-app/src/settings/agents.rs`): "Ring on my own PR comments" (`settings.toggle.pull_requests.own_comments`, storing `pull_requests.own_comments` as `ring` or `quiet`).
- Where people see what agents do (`native/crates/attn-app/src/desktop/provenance.rs`): the agent's tile header shows `tile.<pane>.details` ("Pull request <repo>#<number> details"); hovering opens `tile.<pane>.details.popover` and pressing, ⌘I, or `show-pull-requests` pins it (sharing ⌘I/Tab/pin behavior with [delegation.md](delegation.md)), showing checks, review, and merge cells, merge/watch verdict, and any extra recorded pull requests. Sidebar rows show `<row>.pr`.
- Their own shell: `attn pr` with `--session <id>`, below.

### Agents

- `attn pr` (`cli/attn/src/commands/pr/`, `internal/catalog/content/pr.yaml`, `cmd/attnd/pr.go` for `wait-ready`): `record`, `forget`, `ls`, `watch` (`--mode green|codex|formal-review`, `--reviewer`), `unwatch`, `status`, and `wait-ready` (`--repo`, `--mode`, `--timeout`, `--interval`, `--since`, `--reset`, `--ignore-author`, `--json`; exits 0 ready, 1 checks failed, 2 usage, 3 changes requested, 4 new feedback, 5 merged/closed/error, 124 timeout). Uses the calling session (or `--session <id>` outside a session); `ls`, `watch`, `unwatch`, and `status` also take `--seed <id>` to address the seed's tender (working with `attn seed harvest --when-merged` and seed waits in [garden.md](garden.md)).
- Agent script functions (`attn_record`, `attn_do`): `pr_record`, `pr_forget`, `pr_ls`, `pr_watch`, `pr_unwatch`, and `pr_status` (act as the calling session; `pr_watch` replaces `wait-ready`).
- Profile setting: `attn settings get|set pull_requests.own_comments` (`quiet` or `ring`, [settings.md](settings.md)).
- Prompts: session map (`internal/prompts/content/session/attn-map/pr.md`), delivery reference (`internal/prompts/content/skills/attn/references/delivery.md`), self-report guidance (`internal/prompts/content/session/pull-request-guidance.md`), and inbox watch notices (`Pull request monitor: <what happened> for <pull request>.`, `internal/daemon/session_pull_request_refresh.go`, [inbox.md](inbox.md)).

### Triggers

- `gh pr create` output in Claude Code or Codex automatically records the PR URL on the session (`cli/attn/src/hooks/detect.rs`).
- Recorded pull requests refresh on a cooling cadence (30 s while watched or active, then 2 m and 10 m), sending inbox notices on readiness/feedback changes (respecting `pull_requests.own_comments`) and ending watches if GitHub reports the PR missing for 10 minutes (`internal/daemon/session_pull_request_refresh.go`).
- The daemon polls GitHub for the user's pull requests every 90 seconds (on a named instance only with mock GitHub or `ATTN_GITHUB_POLLING=on`, `internal/daemon/github_polling.go`).

## Driving it

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says, then `bridge wait '{"target":{"key":"home"}}'`. Start the daemon with the mock GitHub exports of the env file ([../SKILL.md](../SKILL.md)), so the home screen lists the fixture's pull requests instead of "GitHub polling is off for instance <name>". On Linux, run every command that reaches the app inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'`, and use the Linux chords: `mod+shift+r` to refresh, `mod+shift+,` for Settings and `mod+alt+h` for home.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-pull-requests.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Each `bridge` call takes a few seconds. Wait for a short-lived state with `bridge wait` on the role and name, as below, instead of reading the tree after a sleep.
- Make an agent folder with `A=$(mktemp -d /tmp/drive-attn-pr-agent.XXXX) && echo "export A=$A" >> $DRIVE_ENV`, and save this fixture as `$A/.attn-mock-agent.json`. `unwatch` comes before `watch` because the first turn whose `includes` matches wins:

```json
{"version": 1, "turns": [
  {"includes": "record pr", "actions": [
    {"type": "attn", "args": ["pr", "record", "https://mock.github.local/northwind/atlas/pull/418"]}]},
  {"includes": "unwatch pr", "actions": [
    {"type": "attn", "args": ["pr", "unwatch", "https://mock.github.local/northwind/atlas/pull/418"]}]},
  {"includes": "watch pr", "actions": [
    {"type": "attn", "args": ["pr", "watch", "https://mock.github.local/northwind/atlas/pull/418"]}]},
  {"includes": "forget pr", "actions": [
    {"type": "attn", "args": ["pr", "forget", "https://mock.github.local/northwind/atlas/pull/418"]}]},
  {"includes": "watch codex", "actions": [
    {"type": "attn", "args": ["pr", "watch", "https://mock.github.local/northwind/atlas/pull/418", "--mode", "codex"]}]},
  {"includes": "watch formal", "actions": [
    {"type": "attn", "args": ["pr", "watch", "https://mock.github.local/northwind/atlas/pull/418", "--mode", "formal-review", "--reviewer", "dana-park"]}]},
  {"includes": "watch bad", "actions": [
    {"type": "attn", "args": ["pr", "watch", "https://mock.github.local/northwind/atlas/pull/418", "--mode", "codex", "--reviewer", "dana-park"]}]},
  {"includes": "status pr", "actions": [
    {"type": "attn", "args": ["pr", "status", "--json"]}]}
]}
```

`<url>` below is `https://mock.github.local/northwind/atlas/pull/418`. `<terminal>` is the agent's terminal id from `wsctl list`.

- **The home screen lists the user's pull requests.** Press `mod+shift+h` (`mod+alt+h` on Linux) so the home screen shows. `bridge tree` holds `home.prs` with the fixture's own pull requests under `home.prs.yours`, `#412` and `#418` among them, and `home.prs.review` with a `home.prs.repo.<repo>` group for each repository with review requests.
- **Refresh with ⌘R.** Add a pull request on the mock GitHub: `curl -s -X POST "$ATTN_MOCK_GH_URL/__control/seed" -H 'content-type: application/json' -d '{"replace":false,"prs":[{"repo":"northwind/atlas","number":500,"title":"Drive the refresh","roles":["author"],"author":"harness-user"}]}'` prints the new count. Press `mod+r`: `home.prs.refresh` is named "Refreshing PRs" and disabled until the daemon answers, and the `requestCount` in `curl -s "$ATTN_MOCK_GH_URL/__control"` grows. `bridge tree` then lists `#500` with "Drive the refresh" under `home.prs.yours`. A failed poll turns the button into an error mark whose description is the reason, and the next refresh clears it. `wsctl refresh-prs` asks for the same poll over the protocol and prints `PR refresh completed`.
- **Approve.** Press a review request's `home.pr.<id>.approve`: `bridge wait '{"target":{"role":"button","name":"Approved"}}'` answers, and `requests` in `/__control` gains a `POST` to that pull request's `/reviews`. The button reads "Approve" again 1.5 s later. Once the daemon marks it approved, the row shows `.approved` and dims, and `home.prs.count` drops by one.
- **Merge asks first.** Press one of your pull requests' `home.pr.<id>.merge`: `home.prs.merge-dialog` shows, a dialog named "Merge PR #<number>?". Press Escape: the dialog goes and the Merge button holds the keyboard. Press Merge again, then `home.prs.merge.confirm`: `bridge wait '{"target":{"role":"button","name":"Merged"}}'` answers, `requests` gains a `PUT` to its `/merge`, and the row leaves the card once its check has shown.
- **Mute.** Press a pull request's `home.pr.<id>.mute`: it leaves the card at once. Mute toggles in the daemon, so the row stays hidden until the daemon reports the pull request muted.
- **Mute a repository and an author, then unmute them.** Press a review group's `home.prs.repo.<repo>.mute`: its group leaves `home.prs.review`. Press a review request's `home.pr.<id>.mute-author`: every pull request by that author leaves the card, and the daemon log has `mute_author`. Open Settings with `mod+,` and press `settings.nav.hygiene`: `settings.muted.repo.<repo>` names the repository and `settings.muted.author.<author>` the author. Press `settings.unmute.repo.<repo>` and `settings.unmute.author.<author>`, then close Settings with `Escape`. The group and the author's rows are back under `home.prs`.
- **Home's card marks a visit.** Press a review request's `home.pr.<id>.open`: the daemon log has `Marking PR <id> as visited`. Seed the mock GitHub again with `replace:true`, every pull request the recipe uses in one payload and this one with a new `headSHA`, and press `home.prs.refresh`: `bridge wait` on `home.pr.<id>.updated` answers, named "Updated". Press `.open` again: `.updated` goes.
- **Home's card marks approval and CI.** A row the user approved, by pressing its Approve or from a seeded `reviews` entry of `APPROVED`, shows `.approved` and dims. `.ci` follows the mock's `mergeableState`: `clean` reads "CI success", `blocked` or `unstable` "CI pending", and `dirty` "CI failure".
- **Home's card marks the merge queue.** Seed a pull request with `"mergeQueueEntry":{"state":"AWAITING_CHECKS","position":2}` (states `QUEUED`, `AWAITING_CHECKS`, `MERGEABLE`, `UNMERGEABLE`, `LOCKED`) and press `mod+r`: its row shows `.queue`, a "Queued #2" tag named "In the merge queue #2: awaiting checks (AWAITING_CHECKS)", beside `.ci`. A pull request without an entry has no `.queue`, and seeding it again without the entry and refreshing removes the tag.
- **Home's tile marks the merge queue too.** With `./attn settings set surfaces_enabled true` and `modules_enabled` off, Home holds island tiles, and the Pull requests tile draws `internal/views/builtin/pull-requests.md` from the daemon's data set, not `home.prs`. Press `sidebar.tile.<profile>/home.tile-view-pull-requests`: a queued pull request's row says "Queue #2" (`queue_said`) before its CI mark. Press `mod+r` after seeding as above. "Queued" would draw as a state dot, so the word is "Queue".
- **An agent records its pull request.** Run `wsctl add-session --cwd $A --agent claude --label pr-agent --id pr-agent --place`, find its terminal in `wsctl list`, and run `wsctl input --id <terminal> --text "record pr" --enter`. `./attn agent peek pr-agent` shows `recorded <url> for session pr-agent`. `./attn pr ls --session pr-agent` lists `mock.github.local/northwind/atlas#418` with `<url>`. Within one 30-second refresh, the row's STATE reads `open`.
- **The pull request on the agent's tile.** Press `sidebar.session.pr-agent`. `<pane>` is the `pane_id` of its tile in `bridge state '{"of":"desktops","includes":"pr-agent"}'`. `bridge wait '{"target":{"key":"tile.<pane>.details"}}'` answers, named "Pull request atlas#418 details". Press it: `bridge wait '{"target":{"key":"tile.<pane>.details.popover"}}'` answers, a dialog named "Pull request atlas#418". In `bridge tree`, `tile.<pane>.details.popover.picked` holds the pull request's title, a button described "Open atlas#418 on GitHub", and the verdict, `tile.<pane>.details.popover.verdict`: `Waiting for GitHub` until attn has fetched the status, then the header's status, capitalized, such as `Open`, under the cells `tile.<pane>.details.popover.gates.0` to `.2`. Once status loads, rest the pointer over Review (`tile.<pane>.details.popover.gates.1`). Its tooltip shows the same exact status as the cell's name in `bridge tree`. Press `Escape` to close it, and reopen it from the palette with `show-pull-requests` or with `bridge key '{"chord":"mod+i"}'` (`mod+shift+i` on Linux).
- **The agent watches.** Run `wsctl input --id <terminal> --text "watch pr" --enter`. Peek shows `watching <url> in green mode for session pr-agent; updates arrive in the agent inbox`. After the next refresh, `./attn pr status --session pr-agent` lists the pull request with MODE `green` and HEALTH `delayed`, because the mock GitHub answers no readiness query. The agent hears nothing yet. Once the watch has been delayed for 10 minutes, `./attn agent peek pr-agent` shows `📬 You have unread items in your attn inbox.` The item is the notice "Pull request monitor: monitoring is delayed for mock.github.local:northwind/atlas#418."
- **The other watch modes.** Run `wsctl input --id <terminal> --text "watch codex" --enter`: peek shows `watching <url> in codex mode for session pr-agent`. Run `wsctl input --id <terminal> --text "watch formal" --enter`: peek shows `in formal-review mode`, and `wsctl input --id <terminal> --text "status pr" --enter` prints JSON with `"watch_mode": "formal-review"` and `"watch_reviewer": "dana-park"`. Run `wsctl input --id <terminal> --text "watch bad" --enter`: a `mock agent error:` block ends `--reviewer is only valid with --mode formal-review`.
- **Unwatch and forget.** Run `wsctl input --id <terminal> --text "unwatch pr" --enter`: peek shows `stopped watching <url> for session pr-agent`, and `./attn pr status --session pr-agent` prints `session pr-agent has no watched pull requests`. Run `wsctl input --id <terminal> --text "forget pr" --enter`: peek shows `forgot <url> for session pr-agent`, `./attn pr ls --session pr-agent` prints `session pr-agent has opened no pull requests`, and `bridge wait '{"target":{"key":"tile.<pane>.details"},"gone":true}'` answers: the pull request leaves the tile header.
- **A closed session's watch.** Record and watch `<url>` with `--session <id>` from outside the agent, then close the session with `./attn agent close <id> -m "done" --source-session <id>`. `./attn pr ls --session <id>` still lists the pull request with MODE `green`, `./attn pr unwatch <url> --session <id>` prints `stopped watching <url> for session <id>`, and `./attn pr status --session <id>` then prints `session <id> has no watched pull requests`. An id the instance never had fails both with `unknown session <id>`. An agent in another profile (`wsctl add-session --profile <id>`) running `attn pr ls`, `watch` or `unwatch` with `--session <id>` gets the same `unknown session <id>`, for a closed or a live session.
- **A harness reports `gh pr create`.** The mock runs no hook, so call the one Claude Code would, as the README allows: with `<terminal>` written out, run `printf '%s' '{"tool_name":"Bash","tool_input":{"command":"gh pr create --fill"},"tool_response":{"stdout":"https://mock.github.local/northwind/atlas/pull/418"}}' | ./attn _hook-tool-use <terminal>`. It exits 0, and `./attn pr ls --session pr-agent` lists `mock.github.local/northwind/atlas#418` again. Forget it with `./attn pr forget <url> --session pr-agent`.
- **From the person's shell.** `./attn pr record <url>` exits 2 with `pr record: no session — pass --session <id>, or run inside an attn session`. `./attn pr record <url> --session pr-agent` prints `recorded <url> for session pr-agent`. `./attn pr wait-ready 418` exits 2 with `pr wait-ready: --repo is required when the target is a number`.
- **Guidance.** Run `./attn prompts render session launch --set self_report_pull_requests=true`. It prints launch instructions with the text that asks an agent to run `attn pr record <url>` right after `gh pr create`. Without the `--set`, that text is absent.
- **Open a pull request in a worktree session.** Set `./attn settings set projects_directory <dir>` to a folder holding a clone, named for the repository and set up as Gotchas says, whose `origin` has the pull request's `headRef` and no local branch of that name. Press `home.pr.<id>.new`: the app sends one `spawn_session` into `<dir>/<repo>` carrying `worktree` (`branch` `origin/<headRef>`, `existing` `true`, `clone_url`), `home` goes at once, and the tile `launch.<session>` lists "Clone <repo>" or "Fetch <repo>", "Check out origin/<headRef>" and "Start <harness>" after its quiet second. `bridge state '{"of":"sessions","expect":{"$some":{"label":"<repo>#<number>","launch":{"steps":{"$some":{"kind":"worktree","state":"running"}}}}}}'` waits for a step. The terminal then replaces the tile in `<dir>/<repo>--<headRef>`, and the agent is labelled `<repo>#<number>`. The recipe for the worktree is in [worktrees.md](worktrees.md). Press `home.pr.<id>.new` again: a second session starts in the same `<dir>/<repo>--<headRef>`, and `./attn worktree list --repo <dir>/<repo>` lists no new worktree. With no clone, the mock's clone URL does not resolve: the Clone step fails on the tile with its reason, Retry, Change… and Close, and no notice shows.
- **Ring on my own PR comments.** Open Settings with `mod+,` and press `settings.nav.agents`. In `bridge tree`, `settings.toggle.pull_requests.own_comments` reads unchecked, and `./attn settings get pull_requests.own_comments` prints an empty line while the setting is unset. Press the switch: it reads checked and the setting prints `ring`. Press it again: the setting prints `quiet`. Run `./attn settings set pull_requests.own_comments ring`: the switch reads checked. The mock GitHub answers no GraphQL, so the notices that the setting decides stay with the wire test, as Gotchas says for the other notices.
- **Proof.** In `$P`, keep these:
  - each `./attn pr` command's output with its exit code
  - `./attn settings get pull_requests.own_comments` after each press of the switch and after the shell's `set`
  - `bridge tree` with Home showing before and after the refresh, the approve, the merge and the mutes
  - `curl -s "$ATTN_MOCK_GH_URL/__control"` after approve and merge
  - `./attn agent peek pr-agent` after each agent turn and after the ring
  - `./attn pr ls --session pr-agent --json` after the record and the forget
  - `bridge shot '{"path":"<P>/pr-home.png"}'` with an Updated and an approved row showing, `<P>/pr-header.png` with the agent's tile, and another shot with a failed Clone step on its launch tile, where `<P>` is the folder's path written out

  Name each file for its way in, such as `pr-refresh-key.txt`.

## Contexts

- **Durability across restarts**: recorded pull requests, watches and what each watch already reported, and muted pull requests, repositories and authors are daemon records and come back after any restart. The 10-minute wait before a delay notice is in-memory, so a restart starts it again. A watch made by a crew member or the chief belongs to the mailbox of the crew member or chief who made it, and outlives the session that made it. `wait-ready` keeps its cursor in the data folder's `pr-wait`, so a later run reports only what is new until `--reset` or `--since`.
- **GitHub hosts**: a refresh or poll changes the list only for the hosts it heard from. A pull request of a host that discovery has not found yet, whose token `gh` refuses, or that `gh auth status` reports as failing keeps its row and its mute. Only a host missing from a `gh auth status` that lists other hosts loses its rows. When `gh` lists no hosts at all, the list stays as it was.
- **Linux**: `attn pr` works the same where the daemon and CLI run on Linux. `session.refreshPRs` is Ctrl+Shift+R there.
- **Outposts**: an agent on an outpost runs `attn pr` through its outpost daemon, and the agent's pull request links reach the home like the agent's state and cost.
- **Profiles**: a session's pull requests belong to the session, and so to the session's profile. The GitHub list on the home screen, and the muted repositories and authors, belong to the daemon: every profile shows the same list. A watch reads `pull_requests.own_comments` from the profile of the session that recorded the pull request.
- **Performance and idle cost**: two sessions on one pull request share one fetch, attn sends no request to a rate-limited host until the host's limit resets, and attn does not ask about a merged pull request again. The GitHub list polls every 90 seconds. Nothing measures the idle cost of the home screen's list or the header. When a change touches the rendering of either, check the rendering for repaints with `docs/internal/perf-testing.md`.
- **Harnesses**: Claude Code and Codex record a pull request from `gh pr create` on their own. Plugin harnesses read the self-report guidance and run `attn pr record`. Every harness gets watch notices in its own inbox.
- **Keyboard and native input**: ⌘R polls. The tile header's popover takes ↑, ↓, Enter (open on GitHub) and `c` (copy the link) only while pinned. While the pointer only hovers, those keys reach the terminal. No macOS menu item claims ⌘R.

## Tests

- Stack: `internal/daemon/pr_poll_outpost_stack_test.go`.
- Wire: `native/crates/attn-app/tests/wire/home_pull_requests.rs`, `native/crates/attn-app/tests/wire/module_pull_requests.rs`, `native/crates/attn-app/tests/wire/tile_header.rs`, `native/crates/attn-app/tests/wire/settings/hygiene.rs`, `native/crates/attn-app/tests/wire/settings/agents.rs`, `internal/daemon/launch_worktree_wire_test.go`, `internal/daemon/session_pull_request*_wire_test.go`, `internal/daemon/pr_*_wire_test.go`, `internal/daemon/pr_host_discovery_wire_test.go`, `internal/daemon/automation_review_origin_wire_test.go`.
- Kernel: `internal/github/*_test.go`, `internal/prreadiness/*_test.go`, `cli/attn/src/hooks/detect.rs`.

## Gotchas

- The mock GitHub answers GraphQL only for the merge queue lookup of the list's poll. A watch on the baseline always reads HEALTH `delayed`, and you cannot drive the watch's ready, failed-checks and feedback notices live. The wire tests cover them.
- `pr wait-ready` runs the user's own `gh` against real GitHub and never reaches the mock. On the baseline you can drive only its usage refusals.
- A daemon started without the mock exports on a named instance polls nothing: the home screen says "GitHub polling is off for instance <name>".
- Record URLs on a host attn has a client for. With the mock that is `mock.github.local`. attn records a `github.com` URL but never refreshes it.
- The mock agent runs no harness hook, so drive `gh pr create` detection by calling `./attn _hook-tool-use <terminal>` with the tool call on stdin, as Claude Code's hook would.
- `attn pr` verbs other than `wait-ready` need a session. From a plain shell, pass `--session <id>`.
- ⌘R and `wsctl refresh-prs` poll the GitHub list only. A session's recorded pull request refreshes on its own 30-second tick.
- "New worktree session" reuses a folder in the Projects Directory only when one of its remotes is the pull request's repository, `https://<host>/<owner>/<repo>.git` or its SSH form. With any other repository by that name, the tile's Clone or Fetch step fails with "<dir>/<repo> holds a different repository: none of its remotes is https://<host>/<owner>/<repo>.git. Move it aside or change the Projects Directory". For a local clone, `git remote set-url origin https://<host>/<owner>/<repo>.git` and `git config url.<local repository>.insteadOf https://<host>/<owner>/<repo>.git` in the clone, so the fetch reaches the local repository.
- To let a launch clone for real, slowly enough to see each step, give the daemon's git a scratch config before the daemon starts. The daemon drops a `GIT_CONFIG_GLOBAL` in the env file but keeps `PATH` ([README.md](README.md)), so put a `git` wrapper first on `PATH` that adds the config. Save `[protocol "ext"] allow = always` and `[url "ext::sh -c sleep% 4;%S% <bare repository>"] insteadOf = https://mock.github.local/<owner>/<repo>.git` as `$P/gitconfig`, with the pull request's `headRef` pushed to the bare repository. Then run `mkdir -p $P/bin && printf '#!/bin/sh\nexport GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=include.path GIT_CONFIG_VALUE_0=%s/gitconfig\nexec %s "$@"\n' $P "$(command -v git)" > $P/bin/git && chmod +x $P/bin/git && echo "export PATH=$P/bin:\$PATH" >> $DRIVE_ENV` once. Each fetch of that URL then waits 4 seconds, from the daemon and from the instance shell, and your own git config still applies.
- "New worktree session" needs a Projects Directory that holds a clone the launch can fetch. The mock serves no Git, so with no clone the tile's Clone step fails. Set `projects_directory` back to its earlier value afterwards. `~/projects` is the default.
- Under `xvfb-run`, the window counts as covered, so a scroll lands only at the next view commit: a `bridge press` on a row below Home's Pull Requests card fold waits for it and times out. Seed the mock with `replace:true` and few enough pull requests that every row shows.
- When the clone's own checkout, or any of its worktrees, is on the pull request's branch, the session starts in that checkout and the launch makes no worktree. Give the clone's checkout another branch to see a worktree made.
- The mock GitHub keeps a merged pull request open. The merged row leaves the list for this run of the app, and comes back after a relaunch.
- Approve and Merge on the baseline reach only the mock, so prove them through its `/__control` `requests`, not through GitHub. Their "Approved" and "Merged" names show for 1.5 seconds, so start the `bridge wait` right after the press.
- Working but wrong: a muted pull request has no way back. Settings lists muted repositories and authors, never single pull requests.
