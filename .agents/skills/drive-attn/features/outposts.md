# Outposts

Agents and terminals on other machines, driven from the home's app. An
outpost is another computer running the same attn build, such as a Linux box,
that the home connects to over a bridge through the user's ssh. Shells, Claude Code and Codex
on an outpost appear in tiles beside local ones, and their state, turns, cost and
pull request links reach the home. The user adds, re-pairs, updates and
removes outposts in Settings. Agents open shells and delegate onto them with
`--host`.

## Sub-features

- `bridge-socket`: every daemon accepts its user's bridge connections on its local bridge socket.
- `outpost-pair`: add an outpost by SSH destination (with an optional name), pinning its host key and daemon ID on first connect.
- `bridge-states`: track each outpost bridge as connecting, connected, stalled, lost, or refused, along with its last error.
- `outpost-connect-terminal`: answer interactive SSH prompts in a focused home terminal so the home reconnects automatically once SSH succeeds.
- `outpost-repair`: Re-pair makes the home forget the outpost's pins and connect again (not offered for dialing machines).
- `outpost-remove`: closes the outpost's terminals across profiles, releases its enrollment, stops its daemon over SSH (or on its next dial for a dialing machine), and forgets it while leaving its files.
- `outpost-update`: installs the home's matching Linux build (`attn` and `attn-pty-host`) over SSH from the banner or machine row, or installs a missing shared terminal host.
- `enrollment`: an outpost's data folder belongs to the home it first accepted until `attn enrollment leave`.
- `remote-terminals`: run shells and agents on an outpost in tiles beside local ones, routing their `attn` commands back to the home.
- `remote-tools`: give outpost agents attn's tools, running local-context tools on the outpost, routing home tools over the bridge, and refusing them while the bridge is down.
- `offline`: a terminal whose outpost is unreachable stays in place, marked offline, and sends no typing.
- `ledger-resume`: a closed outpost session's ledger row names the outpost, and resume brings the session back on that outpost with its conversation and cost ([ledger.md](ledger.md)).
- `garden-resume`: offers Resume on seeds whose closed session ran on an outpost, verifying on press and reporting unreachable outposts separately from missing state ([delegation.md](delegation.md)).
- `markdown-tiles`: opens outpost markdown files as inline-editable tiles (with Refine, annotations, explicit `+ Collab`, and remote images), keeping review documents and views read-only ([markdown.md](markdown.md)).
- `launcher-reads`: runs directory browsing, repository inspection, harness discovery, and worktree creation or deletion on the target outpost while checking the home's open seeds before deleting worktrees.
- `launcher-machines`: with `repository_resolver_enabled` off ([agent-launch.md](agent-launch.md) `launcher-routed`), lists recents across all machines with machine badges and combined harnesses, acting on each row's machine.
- `launcher-addresses`: accepts `<machine>:<path>` (and `home:`) in the launcher to browse or target a specific machine, completing machine names with `Tab` and suggesting other machines when a folder is missing.
- `notebook-sync`: keeps one Notebook folder in sync between the home and its outposts, showing sync status on the outpost row ([notebook.md](notebook.md)).
- `home-move`: moves the home to a connected outpost while preserving running terminals, wrapping up crew and automations, offering pre-flight fixes and rollback, and tracking missing paths to fix afterwards.

## How to get to it

### People

- **Settings → Machines** (`native/crates/attn-app/src/settings/machines.rs`):
  - Machine rows (`settings.machine.home`, then this machine, then `settings.machine.<id>`): arrows or `j`/`k` choose a row; `M` runs Make home, `U` updates, `D` toggles Details (`.details`), `G` edits groups, and `P` edits Projects folder (while `repository_resolver_enabled` is on).
  - Row actions: "Make home" (`settings.machine.<id>.move`), "Update" / "Install shared terminal host" / "Update without it", "Connect in a terminal" (`settings.machine.<id>.connect`), "Re-pair" (not for dialing machines), "Remove" (prompting "Remove and close N terminals" or "Remove and forget N terminals" with Cancel when terminals exist), and "Details" (SSH destination, since, build, daemon ID, host key, last error, notebook sync).
  - "Add a machine" form: optional Name and required SSH destination.
  - Projects folder & clones in Details (while `repository_resolver_enabled` is on): "Projects folder" (`settings.machine.<id>.projects.value`, `.projects.default`, `.projects.change` / `P`, `.projects.field`, `.projects.error`, `.projects.away`) for the machine setting `projects_directory`; with `machines_enabled` also on, "Clones" (`.clones.value`, `.clones.slow`).
  - Home move flow (`native/crates/attn-app/src/settings/machines/fix.rs`):
    - Pre-flight checks (`.move.checks.passed`, `.move.check.<name>`), path groups (`.move.paths.follows`, `.move.paths.same`, `.move.paths.missing` with `.move.paths.missing.<i>` `.name`/`.path`/`.remote`/`.effect`), sleep warning (`.move.sleeps`), moving agents (`.move.agents.<session>` `.subtitle`, `.move.agents.hint`), "Move home to `<machine>`" (`.move.go`), "Check again", "Cancel", and failure banner `.move.failed`.
    - Failed check fixes: "Open in terminal" (`.move.check.<name>.open`) opens a held target shell (`.move.check.<name>.shell`, `.close`) with the fix typed (not run); the Settings chord returns focus to Settings.
    - Wrap-up & progress: `.move.wrap-up`, waiting agents (`.move.waiting.<session>.row` with `.open` and `.stop`), "Cancel move" (`.move.cancel-move`), and six move steps (`.move.step.<n>`).
  - Post-move missing paths under the home row: "Paths that don’t work on `<home>` · `<n>`" (`settings.machine.home.fix.title`), rows `settings.machine.home.fix.<i>` with "Choose folder…" (`.choose`), "Check again" (`settings.machine.home.fix.again`), and "Fix with an agent…" (`settings.machine.home.fix.agent.choose`) menu (`settings.machines.fix.agents`: `.new`, `.member.<id>`). While a fix seed is active, shows `settings.machine.home.fix.agent` (`.who`, `.pulse`, `.open`) and per-row asks (`settings.machine.home.fix.<i>.asked`, `.answer`).
- **Window banners and connection screen**:
  - Outpost updates band (`outpost-updates`, `native/crates/attn-app/src/outpost_updates.rs`): "Update outposts" and dismiss; auto-dismisses 5 seconds after a successful update (pausing on hover).
  - Home move band (`home-move`, `native/crates/attn-app/src/settings/machines.rs`): shows wrap-up count, `<n>/6 <step>` progress, "Retry" `home-move.retry`, `home-move.stop-waiting` and "Dismiss" `home-move.dismiss` when the move stalls or ends, completion, missing-paths notice (`home-move.paths`, "Fix paths" `home-move.fix-paths`), or failed-start rollback (`home-move.roll-back`).
  - Connection band and **Can't reach** screen (`connection.home-lost`, `connection.home-unreachable` with `.retry`, `.update` and `.update-action`, `connection.home-unreachable.roll-back`, `native/crates/attn-app/src/connection.rs`): shown on dialing machines when the home is lost or refused (hidden in favor of `update-run` on a build mismatch), plus rollback after a failed move.
- **Tiles, sidebar, and ledger**:
  - Remote tile header and reach strip (`native/crates/attn-app/src/desktop/host.rs`, `native/crates/attn-app/src/desktop/view.rs`): outpost name (or short mark when narrow) and strip for stalled ("`<name>` not responding"), connecting ("Connecting to `<name>` · typing is not sent"), or unreachable ("`<name>` unreachable · typing is not sent"); unreachable agents are marked offline in the tile header, sidebar, attention queue, Home, and palette.
  - `⌘D` (`terminal.splitVertical`) in an outpost shell opens another shell on the same outpost.
  - Closed outpost sessions in the Sessions ledger show the outpost name and "Reopen" resumes them on that outpost (`native/crates/attn-app/src/ledger/`, [ledger.md](ledger.md)).
- **Launcher** (`native/crates/attn-app/src/launcher/`, keys `new-session.*`): machine badges `new-session.row.<i>.machine` (dimmed when unreachable), status line `new-session.status`, "Browse a machine" rows (`<machine>:<path>` and `home:`, completed with `Tab`), "Found elsewhere" suggestions, and per-machine harness availability. `Enter`, `Tab`'s Where list, `⌘Enter`, and `⌘⌫` act on the highlighted row's machine.
- **Their own shell**: `attn settings list --all` (for `outpost_state`, `outpost_home`, `outpost_last_error`), `attn settings get|set projects_directory`, and `attn enrollment` / `attn home` below. Setup guides: `docs/guide/reference/using-outposts.md` and `docs/guide/reference/remote-home.md`.

### Agents

- `attn terminal open --host <outpost|home>` opens a shell on that machine (`cli/attn/src/commands/terminal/mod.rs`; [terminals.md](terminals.md)); an outpost agent defaults to its own machine and uses `--host home` to reach the home.
- `attn delegate --host <outpost|home>` starts a delegate on that machine ([delegation.md](delegation.md)).
- `attn session reopen <id>` resumes a closed outpost session on its outpost, refusing while unreachable or removed (`internal/daemon/commands_session.go`; [ledger.md](ledger.md)).
- `attn enrollment status`, `attn enrollment join [--name <name>] [--json] <ssh-destination>`, and `attn enrollment leave [--home <home-id>]` (`cli/attn/src/commands/enrollment.rs`).
- `attn home move [--check] [--via <ssh-destination>] [--json] <machine>`, `attn home status`, and `attn home rollback` (`cli/attn/src/commands/home/mod.rs`). While a move wraps up, `attn crew start` and `attn automation run` refuse.
- `attn home paths [--json] [--profile <name|id>]` and tool `home_paths` (`internal/catalog/content/home.yaml`) list missing paths on the home with fix commands such as `attn automation set <id> --path location.path=<folder>` (`internal/catalog/content/automation.yaml`).
- `attn home fix [--crew <member>] [--json] [--profile <name|id>]` and tool `home_fix` (`internal/daemon/home_fix.go`) plant and assign a fix seed (`internal/prompts/content/home/fix-seed.md`, `internal/prompts/content/home/fix-assigned.md`; seed pulse requires `garden_v2_enabled`).
- All other `attn` verbs on an outpost route through the outpost daemon to the home, failing immediately naming the home when unreachable.

### Triggers

- The home dials each outpost, maintains heartbeats, marks bridges stalled or lost on silence, and redials (`internal/daemon/outposts.go`).
- Update runs (`make install`, **Update attn**, `attn update start --staged`) stage reachable outposts before restarting the home and switch them afterwards, offering **Update without it** or `make install WITHOUT=<outpost>` on staging failure (`internal/daemon/update_outposts.go`).
- On a dialing machine, `make install` stages the home and its outposts first and restarts the home on the next dial; **Update attn** on a source-built dialing machine builds and updates from origin's `main` (`internal/daemon/home_update.go`).
- After a new home build, the banner offers to update outposts on older builds, sharing one build across simultaneous same-platform updates (`internal/daemon/outpost_update.go`).
- During home-move wrap-up, scheduled and review triggers pause without advancing cursors, and when the move ends the new home mails each affected profile's Chief the stopped runs (`internal/daemon/home_move_wrap_up.go`).
- At startup, a daemon applies or rolls back any recorded pending home move (`internal/homemove`).
- Messages or rings to an agent on an unreachable outpost wait at the home until reconnect ([inbox.md](inbox.md)).

## Driving it

The app's Settings → Machines page, the Outpost updates band under the title bar (`outpost-updates`, a region named "Outpost updates") and remote tiles are found by key, and `bridge state '{"of":"outposts"}'` returns the outposts the app holds, so a step can wait on a state before reading the screen.

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says. Then run `bridge wait '{"target":{"key":"home"}}'`. On Linux, run every command that reaches the app inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'`. The chords below are macOS's. On Linux, Settings is `mod+shift+,`, a split `mod+shift+d` and a new session `mod+shift+n`.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-outposts.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Make an agent folder with `A=$(mktemp -d /tmp/drive-attn-outposts-agent.XXXX) && echo "export A=$A" >> $DRIVE_ENV`, and save this fixture as `$A/.attn-mock-agent.json`:

```json
{"version": 1, "turns": [
  {"includes": "remote shell", "actions": [
    {"type": "attn", "args": ["terminal", "open", "--host", "drive-op"]}]},
  {"includes": "missing host", "actions": [
    {"type": "attn", "args": ["terminal", "open", "--host", "nowhere"]}]},
  {"includes": "remote delegate", "actions": [
    {"type": "attn", "args": ["delegate", "--host", "drive-op", "--agent", "shell", "--model", "none", "--cwd", "/tmp", "--name", "op-delegate", "--brief", "Drive the outpost refusal"]}]}
]}
```

`<terminal>` below is the agent's terminal id from `wsctl list`.

- An outpost of a named instance installs no skills, because the home passes it only `ATTN_SCRATCH_TOOL_HOME=1` and not the skill-sync exports ([delegation.md](delegation.md#gotchas)). To drive skill installs there, on the outpost run `ATTN_INSTANCE=<name> ~/.local/share/attn-outpost-instances/<name>/attn daemon stop`, then the same binary's `daemon ensure` with `ATTN_SCRATCH_TOOL_HOME=1 ATTN_AUTOMATION=1 ATTN_HARNESS_SKILL_SYNC=1 ATTN_TOOL_HOME=<dataDir>/tool-home` exported, where `<dataDir>` is what `instance resolve --field dataDir` prints there. The home's bridge reconnects to that daemon.
- On a real outpost, after Add, run `.agents/skills/drive-attn/scripts/outpost.sh [--sign-in <provider>]... <instance> <ssh-destination>`. It prints the outpost's tool home and points the outpost's `claude_terminal_executable` and `codex_terminal_executable` at the mock agent there. It refuses an outpost daemon that runs without `ATTN_SCRATCH_TOOL_HOME`. A recipe that needs a real account there passes `--sign-in` once for each provider, `claude` or `agy`, with `ATTN_TEST_ACCOUNTS` naming the command on the outpost. `outpost.sh` then runs `sign-in.sh` in the outpost's tool home, as [Sign in to real accounts](../SKILL.md#sign-in-to-real-accounts) says. With `--sign-in claude`, the outpost's `claude_terminal_executable` names the real Claude Code signed in to the test account instead of the mock.

- **No outposts yet.** Run `wsctl outposts`. It prints an empty `outposts_updated`. `bridge key '{"chord":"mod+,"}'` opens `settings-dialog`, and `settings.nav.machines` opens the Machines page with only this machine's row.
- **Enrollment on the home.** Run `./attn enrollment status`. It prints `daemon:` with this daemon's id, `home id:` with the home's `h-` id and `enrollment: home`. `./attn enrollment leave` prints `not enrolled to another home`.
- **Add an outpost in Settings.** Press `settings.nav.machines`. `bridge type '{"target":{"key":"settings.machines.name"},"text":"drive-op"}'`, type `unreachable.invalid` into `settings.machines.destination` and press `Enter`. `bridge state '{"of":"outposts","expect":{"$some":{"name":"drive-op","state":"lost"}}}'` answers with the row and its `id`. `bridge find` of `settings.machine.<id>.state` reads `lost`. Press `settings.machine.<id>` to choose the row, then `settings.machine.<id>.details-toggle`: `settings.machine.<id>.error.text` reads ssh's stderr. An ssh refusal offers `settings.machine.<id>.connect`, Connect in a terminal.
- **Answer ssh in a terminal.**
  - Add a destination whose host key is unknown or whose authentication needs your answer. That outpost's row reads `refused`, shows ssh's stderr verbatim and offers **Connect in a terminal**.
  - Press `settings.machine.<id>.connect`: Settings closes and a focused home terminal opens beside the active tile.
  - Answer ssh's host-key, passphrase, password, 2FA or security-key prompt there. When ssh succeeds, `wsctl outposts` reads `connected` without another action.
  - The terminal stays open with its output. Close it with ⌘W. The terminal appears in no queue, home-screen agent list or live or closed ledger list.
  - If you answer `no` at the host-key prompt, ssh exits 255 and the tile stays with its output and a Resume button. Resume runs ssh again in the same `Connect to <name>` tile, and **Connect in a terminal** then focuses that tile instead of opening another. After a successful connection, Resume refuses with `outpost <name> has no ssh refusal to answer in a terminal`.
  - With a changed host key, the terminal shows ssh's refusal and the row stays refused. Follow ssh's message after checking the machine's identity, then try again.
  - Background master creation pauses while the prompt is open, including across a home daemon restart. Remove cancels an unfinished prompt before stopping the outpost's master.
- **The name home is reserved.** Type `home` into the name and any destination, and press `Enter`: `settings.machines.error` reads `machine name "home" is reserved for the home; choose another name`.
- **An agent reaches for the outpost.** Run `wsctl add-session --cwd $A --agent claude --label op-agent --id op-agent --place`, find its terminal in `wsctl list`, and run `wsctl input --id <terminal> --text "remote shell" --enter`. `./attn agent peek op-agent` shows the refusal `drive-op is unreachable; this needs it now`. `wsctl input --id <terminal> --text "missing host" --enter` shows `no machine "nowhere"; machines: home, …`. `wsctl input --id <terminal> --text "remote delegate" --enter` shows `delegate: drive-op is unreachable; this needs it now`, refused before the delegation is accepted.
- **Re-pair.** On an ssh outpost, press `settings.machine.<id>.repair`: the state reads `lost` again, after a moment of `connecting`. Nothing was pinned here, since the outpost never answered. `go test ./cmd/attnd -run TestSSH -v` below checks pins.
- **Remove.** Press `settings.machine.<id>.remove`: with no terminals, `bridge wait '{"target":{"key":"settings.machine.<id>"},"gone":true}'` answers and `wsctl outposts` lists none. With terminals, the button reads "Remove and close N terminals", or "Remove and forget N terminals" while the outpost is unreachable, beside `settings.machine.<id>.cancel`; press it again to remove. While the outpost is unreachable, `settings.machine.<id>.remove-note` says what keeps running there: for an ssh outpost, what ssh may fail to stop; for a machine that dials the home, that it leaves and stops the home's shells at its next dial, which `TestAReverseOutpostShowsItsDialAndBothWaysOutEndIt` proves.
- **A failed move check's fix.** Run `./scripts/test-go.sh --packages -run TestHomeMovePreflightRefusesNamingTheCauseAndHoldsAFixShellUntilTheCheckPasses -v ./cmd/attnd`. With linger off on the outpost, the linger check names `loginctl enable-linger <user>` as its fix. A shell spawned with `placement.move_check` opens on the outpost with the fix typed and no tile. A check that still fails keeps it. The check run that finds linger on closes it. The move's own start closes every fix shell, also one held on a third machine that is unreachable when the move starts, so the moved home holds none. In the app, `cargo test -p attn-app --test wire settings::machines` covers Open in terminal, the keyboard (also once focus moves to another control, when Tab reaches the shell and a paste follows at once, and when Tab reaches another check's shell after one refused to open while disconnected), the re-check, a refused spawn, Close terminal and Cancel (also while the shell is still starting, and when the link drops before the home answers the spawn), and the Chief button in a profile whose Chief is not keyed `chief`. Live, this needs a Mac home: a Linux home's app has no `--via`, so its checks stop at reach back before the target checks linger.
- **Install from scratch, update and remove.** Run `node scripts/verify-ssh-outposts/install.mjs --help` for the named Mac and Linux check. It checks fresh Add, Notebook sync, shell survival through Update, remote daemon stop on Remove, retained files and unchanged default-instance files and processes. Keep its receipts, including upload time.
- **A home id outlives its daemon.** Run `./scripts/test-go.sh --packages -run TestAHomeIDOutlivesTheDaemonThatRanTheHome -v ./cmd/attnd`. An outpost enrolled by the build before home ids takes the home id at its first bridge and keeps its shell, its copied settings, its Notebook folders and sync state. Another daemon id presenting the same home id bridges with the shell alive and syncs the Notebook without moving a copy aside. A daemon presenting another home id is refused by name, and a daemon recorded as an outpost never acts as the home.
- **A rollback to the build before home ids.** Run `./scripts/test-go.sh --packages -run TestAHomeIDOutlivesTheDaemonThatRanTheHome -v ./cmd/attnd`. A home and its outpost upgraded from the build before home ids, restored with `attn db restore` and started on that build again both start and bridge, because `enrollment.json` keeps `home_daemon_id` for that build. Upgraded again, the outpost re-keys what that build stored under the home's daemon id, so the home keeps its home id, the outpost's shell keeps its pid and screen through every step, and no upgrade moves the Notebook copy aside. The build before home ids resets its Notebook sync state at the rollback, because `attn db restore` does not restore that state.
- **Another home's Add.** Run `./scripts/test-go.sh --packages -run TestOutpostsPairRestartRefuseSecondHomeAndRelease -v ./cmd/attnd`. A first home pairs, keeps its pins through an outpost restart and runs a shell there. A second home on another build adds the same outpost. Before it installs anything, attn refuses the second home, and the refusal names both homes and `attn enrollment leave`. The outpost's binary is unchanged, and the second home's Remove of its refused row leaves the first home's enrollment, bridge, build and shell PID in place. After the first home removes the outpost, the second home's Repair connects.
- **Finish Add after authentication.** Run `go test ./cmd/attnd -run TestSSHUnpairedAddFinishesAfterAuthentication -v`. In the test, ssh first refuses a host key. The test then creates the master out of band, as the terminal does, and checks that installation and pairing finish without Update. Its restart case checks that the saved unpaired row resumes Add.
- **No repeat install after a refusal.** Run `go test ./internal/daemon -run TestAnUnpairedOutpostShowsWhyItsInstallFailedAndDoesNotRepeatIt -v`. The test fakes the clock and the external SSH refusal. It checks that the home makes one install attempt across repeated retries and continued probes, and one new attempt after Update.
- **One build for outposts updating at once.** Run `go test ./internal/outpostbuild -run TestOutpostsUpdatingAtOnceShareOneBuild -v`. Two outposts on one platform acquire at once, and the release server serves each binary once. For a real build, run `go run ./scripts/outpost-build-probe --callers 2 --home <attnd> --repository <checkout> --cache <empty dir>`. Both callers report building and print the same digests.
- **Pair through ssh.** Run `go test ./cmd/attnd -run TestSSH -v`. The fake ssh models a Linux machine, and the real `_bridge` starts its daemon. The test opens a shell, exits its master, observes lost then connected, reattaches and types again. For a real route, run `scripts/verify-ssh-outposts/transport.mjs` with a fresh named instance. Add installs the matching binary.
- **Typing order and unanswered keys.** Run `./scripts/test-go.sh --packages -run 'TestRemote(Input|Reload|TerminalRefusals|TileActions|Wait)' -v ./cmd/attnd`. It drives real paired daemons through the app protocol: later keys echo while an earlier answer is held, resizes precede later keys, reloads wait, and remote actions leave local typing responsive. Keys still unanswered at bridge loss produce probe and support-trace errors without a refusal flash. A refusal of keys sent while offline or connecting names the terminal, and those keys never reach the terminal. Use `scripts/verify-ssh-outposts/transport.mjs --mode idle` to measure typing echo on a real route.
- **Shells, agents, offline tiles and updates.**
  - Add the Linux box's ssh destination in Settings. Add installs the home's build for the same instance name.
  - Run `wsctl add-session --host <name> --agent shell --cwd <dir>`: it opens a shell there and its tile header's `tile.<leaf>.host` is named for the outpost.
  - With that shell's tile active, press `mod+d` (`terminal.splitVertical`): a second shell opens beside it with the same host.
  - Make only the test outpost's connection silent: after 3 seconds, `tile.<runtime id>.reach` reads `<name> not responding`. After 60 seconds, it reads `<name> unreachable · typing is not sent`, the row's state reads `lost`, and `tile.<leaf>.state` reads `offline`.
  - Restore the connection: the strip goes and the tile shows the current screen.
  - Re-pair while that outpost cannot answer: its tiles read `Connecting to <name> · typing is not sent`. Restore it and check that this notice clears too.
  - With a different build, the `outpost-updates` band and the chosen row's "Update" install the home's build and reconnect. The shell keeps its PID.
  - Change a file outside `native/` in the worktree and run `make install INSTANCE=<instance>`: it prints `Update run:` phases and the outpost's row, the row's `staging: sending` comes before `Update run: applying`, and the home's `daemon.log` has an `update run <id>:` line for each step. The outpost is offline from its `daemon.log`'s `home bridge closed` to the `state_since` of its `connected` row in `wsctl outposts`, and the shell keeps its PID.
  - The baseline cannot do this, as Gotchas says. Drive these through a fake ssh and a second daemon (Connect in a terminal, a remote shell, its split and a remote agent, stalled, unreachable and connecting tiles, refused typing never replayed, the offline queue, Home and palette, Re-pair and Remove). On a tile, `tile.<runtime id>.status` is the strip, and `tile.<runtime id>.screen-on` reads `The screen is on <name>.` on a tile that never showed the screen.
- **Launcher reads on an outpost.** Run `./scripts/test-go.sh --packages -run TestLauncherReadsRunOnTheNamedOutpost -v ./cmd/attnd`. Through the app protocol, each read with `host` answers from the outpost's registry and harnesses, and with the outpost lost each fails at once with `<name> is unreachable; this needs it now`. On a Linux box, `wsctl request --event browse_directory_result --json '{"cmd":"browse_directory","host":"<name>","input_path":"~/","request_id":"b1"}'` lists that machine's home with its `home_path`, and `--json '{"cmd":"agent_catalog","host":"<name>","request_id":"c1"}' --event agent_catalog_result` lists the harnesses installed there.
- **Machine paths in the launcher.** With an outpost added, press `mod+n` and type `ai` with `bridge type`: the first row is a machine row under "Browse a machine", reading `ai-sandbox:`. Press Tab: the field reads `ai-sandbox:~/` and the rows are that machine's folders. A recent's machine badge is `new-session.row.<i>.machine`. Type a folder that only another machine has: `new-session.status` reads `<dir> is not on <name>` and a row under "Found elsewhere" names the machine that has it. The baseline cannot do this: it needs a reachable outpost.
- **Agent tools on an outpost.** On the same Linux box, with Claude Code installed there in a scratch home, as the preconditions say:
  - Plant a seed at the home.
  - Run `wsctl add-session --host <name> --agent claude --cwd <dir> --id op-claude --place --initial-prompt-file <file>` with a prompt asking it to note on that seed with the attn MCP tool `attn_do` and do nothing else. Answer Claude's folder trust question with `wsctl input --id op-claude --text $'\e[B'`, then `$'\r'`.
  - `./attn seed notes <seed>` at the home shows the note by `op-claude`. On the outpost, `grep 'agent tools' <outpost data dir>/daemon.log` shows `seed_note by terminal <id> (session op-claude): ok`.
  - The baseline cannot do this either.
- **Resume an outpost session from the ledger.** On the same Linux box, with Claude Code installed there in a scratch home, as the preconditions say:
  - Run `wsctl add-session --host <name> --agent claude --cwd <dir> --label op-claude --id op-claude`, send it `wsctl input --id <terminal> --text "hello" --enter`, and wait for `waiting_input` in `./attn agent list`.
  - Close it with `./attn agent close op-claude -m "outpost drive" --source-session op-claude`.
  - Open the ledger with `sessions.open` and press `ledger.scope.closed`: `ledger.row.op-claude.meta` names the outpost, and the row offers no Keep conversation or Show worktree ([ledger.md](ledger.md)).
  - Press `ledger.row.op-claude.verb` ("Reopen"): `op-claude` comes back under the same id, its tile's `tile.<leaf>.host` is named for the outpost, and after the next turn `./attn session show op-claude`'s `usage` line counts the earlier tokens and the new ones.
  - Close it again and run `./attn session reopen op-claude`: it prints `op-claude reopened in <dir>` and returns on the same outpost.
  - Close it once more, cut the outpost's network, and once its row's state reads `lost` run `./attn session reopen op-claude`: it exits 1 with `session reopen: <name> is unreachable; this needs it now`, and `./attn session show op-claude` still shows `state      closed`.
  - The baseline cannot do this either.
- **Proof.** In `$P`, keep these:
  - each `wsctl outposts`, `./attn` and `bridge` answer with its exit code
  - `bridge state '{"of":"outposts"}'` after each state change
  - `./attn agent peek op-agent` after each turn
  - `bridge tree` of the `op-claude` ledger row and `./attn session show op-claude` after each close, resume and refusal
  - the output of `go test ./cmd/attnd -run TestSSH -v`
  - `bridge shot '{"path":"<P>/outposts-settings.png"}'` with the Outposts page showing the row, where `<P>` is the folder's path written out

  Name each file for its way in, such as `outposts-settings-add.txt`.

## Contexts

- **Durability across restarts**: the outpost list, its pins, and an outpost's enrollment persist across restarts, and the home redials automatically. Remote shells keep running across bridge drops and daemon restarts and restore their screens on reconnect (or mark recoverable if the process exited). Accepted delegations onto outposts resume after a home restart.
- **Linux**: the outpost daemon runs on Linux detached from SSH, built with `make build-linux-amd64` or `make build-linux-arm64`. Linux keybindings: `Ctrl+Shift+,` for Settings, `Ctrl+Shift+D` (`terminal.splitVertical`), `Ctrl+Shift+N` for new session, and `Ctrl+Enter` / `Ctrl+Backspace` in the launcher.
- **Profiles**: outposts belong to the home and serve every profile. A terminal on an outpost belongs to the profile that started it, and Remove closes the outpost's terminals in every profile.
- **Performance and idle cost**: each connected bridge exchanges a heartbeat every 0.5 seconds. `scripts/verify-ssh-outposts/transport.mjs --mode idle` measures typing latency against an echo through the same SSH master.
- **Harnesses**: a new session runs on an outpost when that outpost offers the harness with its own executable and credentials, refusing otherwise with `agent "<id>" is not available on <machine>`. A plugin harness also requires its plugin at the home. Chat sessions on an outpost run in the outpost's own harness host and stream to the app over the bridge. Chief and crew run only at the home and are refused on outposts.
- **Keyboard and native input**: `⌘D` (`Ctrl+Shift+D` on Linux) in an outpost shell opens another shell on that outpost. Keys, resizes, and pointer events stream in order while connected or stalled. A refused key flashes red and counts as possibly unsent; unanswered keys at bridge loss do not flash and are never retried.
- **Compatibility across versions**: the home and outpost must run the same build and instance name. Add finishes across SSH authentication and home restarts; after a failed install, no new install runs until Update or Re-pair. Re-pair clears pins and repeats Add; Update installs the home's build on a mismatched or empty outpost.
- **Flow**: an offline agent keeps its attention queue row, marked offline, while Next, automatic advance, `⌘J`, and waiting counts skip it and settle, snooze, unsnooze, and countdown cancel are hidden.

## Tests

- Wire: `internal/bridge/*_test.go`, `internal/daemon/outposts_wire_test.go`, `native/crates/attn-app/tests/wire/launcher_outposts.rs`, `native/crates/attn-app/tests/wire/settings/machines.rs`, `native/crates/attn-app/tests/wire/outpost_updates.rs`, `native/crates/attn-app/tests/wire/remote_shell.rs`, `native/crates/attn-app/tests/wire/remote_agents.rs`, `native/crates/attn-app/tests/wire/outpost_paths.rs`, `native/crates/attn-app/tests/wire/tile_header.rs`, `native/crates/attn-app/tests/wire/terminal_annotations.rs`, `native/crates/attn-app/tests/wire/keys.rs`, `native/crates/attn-app/tests/wire/ledger.rs`.
- Stack: `cmd/attnd/outposts_stack_test.go`, `cmd/attnd/bridge_transport_stack_test.go`, `cmd/attnd/home_move_stack_test.go`, `cmd/attnd/home_move_wrap_up_stack_test.go`, `cmd/attnd/home_fix_stack_test.go`, `cmd/attnd/outpost_connect_terminal_stack_test.go`, `cmd/attnd/outpost_*_stack_test.go`, `cmd/attnd/update_outposts_stack_test.go`, `cmd/attnd/update_staged_stack_test.go`, `cmd/attnd/app_machine_staged_stack_test.go`, `cmd/attnd/remote_*_stack_test.go`, `cmd/attnd/courier_bridge_stack_test.go`, `cmd/attnd/acp_chat_outpost_stack_test.go`, `cmd/attnd/outpost_enrollment_stack_test.go`, `cmd/attnd/settings_outpost_stack_test.go`, `cmd/attnd/delegate_outpost_stack_test.go`, `cmd/attnd/session_reopen_outpost_stack_test.go`, `cmd/attnd/garden_resume_outpost_stack_test.go`, `cmd/attnd/launcher_reads_stack_test.go`, `cmd/attnd/agent_tools_outpost_stack_test.go`, `cmd/attnd/remote_worktree_delete_stack_test.go`, `scripts/verify-outpost-ledger-resume.sh`, `scripts/verify-ssh-outposts/install.mjs`, `scripts/verify-ssh-outposts/transport.mjs`.
- Kernel: `internal/outpostbuild/*_test.go`.

## Gotchas

- The baseline has nothing to connect to: an added outpost ends `lost`, or `refused` when ssh refuses authentication or a host key. `go test ./cmd/attnd -run TestSSH -v` proves the bridge states only. Shells, agents, offline tiles, ledger resume, notebook sync and updates need a Linux box with the setup in `docs/guide/reference/using-outposts.md`. That outpost's daemon gets the home's `ATTN_SCRATCH_TOOL_HOME` and `ATTN_HEADLESS_TASKS` over ssh, so it refuses headless tasks and looks for Claude Code's and Codex's homes in `tool-home` inside its own data folder, never in your homes there. [Driving it](#driving-it) sets up its harnesses.
- A named instance pairs only with an outpost of the same instance name, never with production or another name. `go test ./cmd/attnd -run TestSSH -v` sidesteps this with two daemons in temporary data folders.
- On an outpost newly added or joined, the home refuses a spawn there until the outpost's first sync of the Notebook folder completes, with `<name>'s first sync of the Notebook folder <root> has not completed: …`. Wait until `wsctl outposts` shows that outpost's `"notebook"` with `"state":"in_sync"` before you spawn on it.
- On an outpost its home dials, every outpost command refuses, such as `this machine is an outpost; add an outpost at its home`. A machine that dials its home relays its apps to the home, so the home answers them there.
- The bridge uses the user's OpenSSH configuration. Every background command uses BatchMode and shows ssh's stderr on failure. The master survives a lost bridge and a home restart. Remove and instance clean exit the master.
- `attn enrollment` reads the data folder of the attn it runs as. Run it on the outpost to see the outpost's side. On the home it always says `home`.
- Stalled and connecting notices appear only on tiles. Sidebar, attention queue and home screen offline marking still follows reachability. Connecting refuses typing, while stalled keeps sending typing.
- Working but wrong: the ledger's "Reopen" and `attn session reopen` say Reopen where the glossary says resume. Files on an outpost do not open on the Mac yet: Open in editor and ⌘-clicked paths in an outpost shell fail and name the outpost.
