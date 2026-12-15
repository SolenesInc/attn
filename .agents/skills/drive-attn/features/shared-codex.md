# Shared Codex

Codex terminals on the same machine and in the same profile share one
Codex app-server. attn keeps that
app-server updated and restarts it. A conversation can then outlive the terminal
that showed it. When a terminal switches to another conversation, the first
conversation keeps running as a hidden session. A hidden session still queues
and takes messages, and the user can still answer its approvals. When a newer
Codex is out, attn offers to install it, moves the app-server to the new Codex
once no turn runs, and offers to reload the tiles still on the old Codex.
`docs/guide/reference/using-shared-codex.md` is the user's guide.

## Sub-features

- `codex-status`: the Codex the app-server runs, the installed and latest ones, a pending restart and what it waits on, and the tiles on an older Codex.
- `codex-hidden`: a conversation no tile shows stays live and hidden, in the ledger and, optionally, the queue.
- `codex-approval`: an approval waits in the conversation until the user answers it, either in the conversation's tile or after opening the conversation in a tile.
- `codex-update`: attn checks daily for a newer Codex and offers it. Install runs Codex's own update in a terminal tile.
- `codex-restart`: the app-server moves to the installed Codex once no turn runs, or now on request. If the new Codex fails to start, the old one keeps running.
- `codex-reload-tiles`: restart the tiles still on an older Codex, in the same conversations.
- `codex-names`: a session's name and its Codex conversation's name follow each other.
- `codex-stuck-working`: a visible tile's terminal can stick on `working` while its conversation is idle (`docs/internal/harnesses/codex.md` has the cause). After 5 s, and again 5 s after the last MCP server finishes starting, attn checks the server. With no background terminal and no MCP server still starting on that terminal's connection, the tile follows the server's status until the terminal reports again. `attn state explain` shows `program_status working` then `app_server idle`. Only stock Codex reproduces it: the mock does not model the TUI's MCP startup.
- `codex-side`: `/side` forks an ephemeral conversation in the terminal. `attn` commands an agent makes there act as the session on screen, and the side's hooks change nothing on that session. Only stock Codex opens a real side; the mock does not model `/side`, and the wire test uses the fake's.
- `codex-tools`: each conversation's config carries attn's server and its launch prompt leaves the CLI teaching to the tools ([agent-tools.md](agent-tools.md) `tools-codex`).
- `codex-compact`: `attn agent close --self --compact` and `attn seed wait` compact a Codex conversation through `thread/compact/start` before the session closes. A Codex session an older attn started in a terminal of its own cannot compact until a reload moves it onto the app-server: `attn agent close --self --compact` refuses it, saying so, and `attn seed wait` closes it plainly. [agent-launch.md](agent-launch.md) `close-compact` holds the rules, the recipe and the tests.

## How to get to it

### People

- **Settings → Attention queue** (`native/crates/attn-app/src/settings/hygiene.rs`): "Show hidden sessions in the queue" (`settings.switch.queue_show_hidden_sessions`, setting `queue_show_hidden_sessions`, on by default).
- The Codex updates band at the top of the window, `codex-updates`, whose `codex-updates.text` says the stage, with Install (`.install`), Restart now (`.restart`), Retry (`.retry`) or Reload tiles (`.reload`) as each applies, and a confirmation, `shared-codex-confirm-dialog`, before a restart or a reload (`native/crates/attn-app/src/harness/codex/mod.rs`). `.dismiss-update` and `.dismiss-old-tiles` close the band. After the user closes the band, the same offer stays under the bell.
- Palette, while each applies (`native/crates/attn-app/src/harness/codex/mod.rs`): `install-codex-update` ("Install Codex update"), `restart-shared-codex-now` ("Restart shared Codex now"), `retry-shared-codex-restart` ("Retry shared Codex restart") and `reload-old-codex-tiles` ("Reload old Codex tiles"). With outposts, the install row splits into `install-codex-update-home`, `install-codex-update-<outpost id>` and `install-codex-update-all`.
- In a shared Codex terminal, `/new`, `/fork`, `/resume <id>` and `/agents` switch the terminal's conversation. `/fork` also offers to open the original beside the fork ([ledger.md](ledger.md) `fork-offer`).
- In a shared Codex terminal, `/side` opens a side conversation, ctrl-/ switches between it and its parent, and ctrl-c closes it.
- Where people see what agents do: a hidden session is marked `hidden` in the ledger ([ledger.md](ledger.md)) and queues without a desktop chip ([queue-flow.md](queue-flow.md)).
- Their own shell: the verbs below.

### Agents

- `attn codex status [--profile <name|id>] [--json]`, `attn codex update [--profile]` and `attn codex restart [--now] [--profile]` (`cli/attn/src/commands/codex.rs`). Inside a session, these commands act on the session's profile. Each takes `--machine <name|id>` or `--all` and defaults to the machine running the command.
- Prompts: `attn opened this conversation.`, typed into a conversation attn opens in the app-server (`internal/prompts/content/session/codex-opened.md`).

### Triggers

- When the first shared terminal opens, attn starts the app-server as a terminal of its own. attn stops the app-server when no open session and no shared terminal needs it (`internal/harness/internal/codex/shared.go`).
- Once a day attn asks `codex doctor` for the latest Codex, and attn reads the installed Codex when a shared terminal opens, when the app-server starts and when an update it ran finishes (`internal/harness/internal/codex/versions.go` and `update.go`).
- When the installed Codex differs from the one the app-server runs, attn restarts the app-server once no turn runs and every shared terminal has finished starting (`internal/harness/internal/codex/restart.go`).
- `--now` relaunches terminals still starting. Like any reload, it gives a Codex that has not taken the prompt it was started with, such as an automation's, that prompt again. A relaunch that fails settles the run or delegation with the reason (`relaunchStarting`, `internal/harness/internal/codex/restart.go`).
- attn answers Codex's folder trust question for a folder where an agent session already started a conversation, or whose repository Codex already trusts (`docs/guide/reference/using-shared-codex.md`). A Codex still at the question reads `waiting_input` with reason `folder_trust_question` from 10 seconds after launch, as a Claude does.

## Driving it

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says, then `bridge wait '{"target":{"key":"home"}}'`. On Linux, run every command that reaches the app inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'`, and press `mod+alt+k` for the palette and `mod+shift+,` for Settings where macOS has `mod+shift+k` and `mod+,`. At the repository root, run `R=$PWD && echo "export R=$R" >> $DRIVE_ENV`.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-codex.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Make an agent folder with `C=$(mktemp -d /tmp/drive-attn-codex-agent.XXXX) && echo "export C=$C" >> $DRIVE_ENV`, and save this fixture as `$C/.attn-mock-agent.json`. The setting `"approval": true` makes the mock ask before it replies:

```json
{"version": 1, "turns": [
  {"includes": "hello", "actions": [{"type": "reply", "text": "hello back"}]},
  {"includes": "approve", "actions": [{"type": "reply", "text": "ran it", "approval": true}]},
  {"includes": "slow", "actions": [{"type": "delay", "ms": 600000}, {"type": "reply", "text": "slow done"}]}
]}
```

`<profile>` is the profile's name. `<terminal>` is the agent's terminal id from `wsctl list`. `<P>` is the proof folder's path written out.

- **Hidden sessions in the queue.** Open Settings with `mod+,`, press `settings.nav.hygiene`, then `settings.switch.queue_show_hidden_sessions`: `./attn settings get queue_show_hidden_sessions` prints `false`, since the switch starts on. Press it again and it prints `true`. Press `Escape`.
- **A shared terminal starts the app-server.** First run `./attn settings set auto_approve_enabled false`, before the terminal starts, so the user reviews the approval below. Run `wsctl add-session --cwd $C --agent codex --label shared-one --id shared-one --place`. `./attn codex status` prints `server  1.0.0`, `installed  1.0.0` and `restart  none`. Run `wsctl input --id <terminal> --text "hello" --enter`: `./attn agent list` shows `shared-one` as `waiting_input`.
- **An approval.** With Auto-approve disabled before launch, run `wsctl input --id <terminal> --text "approve" --enter`. `./attn agent list` shows `pending_approval`, and `./attn agent peek shared-one` shows `Allow the command to run?`. Run `wsctl input --id <terminal> --enter`: the turn runs, peek shows `• ran it`, and the state is `waiting_input`. Put the setting back with `./attn settings set auto_approve_enabled true` after the run.
- **A switch leaves a hidden session.** Run `wsctl input --id <terminal> --text "/new" --enter`. The tile shows a new session at once, and `./attn session show shared-one` prints `state      waiting_input (hidden)`. `./attn session list` says the same. With the queue on, the old session keeps its row `queue-turn.shared-one`, whose `.slot` reads that it has no tile. Press `mod+shift+l` (`mod+alt+l` on Linux): its ledger row `ledger.row.shared-one.meta` reads `hidden`.
- **Switch back by id.** The tile's screen names its conversation, `Conversation mock-<id>`. Note `shared-one`'s conversation id before `/new`. Run `wsctl input --id <terminal> --text "/resume mock-<id>" --enter`: `wsctl list` shows the terminal on `shared-one` again, `./attn session show shared-one` drops `(hidden)`, and the conversation `/new` made is listed `idle (hidden)`. Run `/new` once more, then `wsctl input --id <terminal> --text "/agents mock-<id>" --enter`: the terminal is back on `shared-one`. Switching back keeps the keyboard in the tile.
- **A hidden approval.** Press a hidden session's row in the queue: its tile lands with the keyboard, so Enter answers the approval in the tile.
- **Restart once idle, then now.** Run `./attn codex restart`. It prints `Shared Codex of profile <profile> restarts once no turn runs.`, and `./attn codex status` shows the restart until the line is back to `restart  none`. Run `./attn codex restart --now`: it prints `Restarting shared Codex of profile <profile> now.`, and once the terminal reconnects, peek shows its conversation again. The baseline mock cannot reconnect, so that post-restart assertion fails there. See Gotchas.
- **Status as JSON.** Run `./attn codex status --json`: it prints `executable`, `profile_id` and `profile_name`, and `shared_codex` with `installed_version`, `latest_version`, `restart` and `running_version`.
- **Update without a known install.** Run `./attn codex update`. With the baseline's mock it prints `Could not detect how Codex was installed`, then the status, and exits 1.
- **Update, install and reload tiles.** Make a mock Codex install that reports 1.0.0 with 1.1.0 out, and restart the instance on it:

```bash
X=$(mktemp -d /tmp/drive-attn-codex-install.XXXX) && echo "export X=$X" >> $DRIVE_ENV
echo 1.0.0 > $X/version; echo 1.1.0 > $X/latest
printf '#!/bin/sh\nATTN_MOCK_CODEX_STATE_DIR=%s exec %s "$@"\n' "$X" "$R/app/scripts/real-app-harness/mockAgent.mjs" > $X/codex
chmod +x $X/codex
echo "export ATTN_CODEX_EXECUTABLE=$X/codex" >> $DRIVE_ENV
./attn instance stop-app
"$(./attn instance resolve --field appDaemon)" daemon stop
bridge --launch ping
```

  Start another shared terminal with a new id, `wsctl add-session --cwd $C --agent codex --label shared-update --id shared-update --place` (the earlier `shared-one` and its hidden conversation still exist after the restart). Send the new terminal `hello`, and wait for `waiting_input` so you can resume its conversation after closing it. `bridge wait '{"target":{"key":"codex-updates.install"}}'` answers, and `bridge find '{"target":{"key":"codex-updates.text"}}'` reads `Codex 1.1.0 is available.` Press `mod+shift+k` and type `Install Codex update`: `palette.row.command:install-codex-update` shows. Press `Escape`. Press `codex-updates.install`: a new shell tile prints `Codex updated to 1.1.0`, and `codex-updates.text` reads `Codex 1.1.0 is running.` with a count of the tiles that still run an older Codex. `./attn codex status` prints `server  1.1.0` and an `old tiles` line naming them. Run the palette's `reload-old-codex-tiles`, "Reload old Codex tiles": `shared-codex-confirm-dialog` asks `Reload 1 Codex tile?`. Press `shared-codex-confirm.confirm`. The band closes, and `./attn codex status` has no `old tiles` line.
- **Update from the shell, reload from the band.** Run `echo 1.2.0 > $X/latest` and `./attn codex update`: it prints `Codex updated to 1.2.0` and the status with `restart  restarting`. Once no turn runs, `./attn codex status` prints `server  1.2.0`, and `codex-updates.text` reads `Codex 1.2.0 is running.` with `codex-updates.reload`. Press it, then `shared-codex-confirm.confirm`: the `old tiles` line disappears.
- **Restart now, from the palette and the band.** Start a shared terminal (`--id shared-slow`), send it `slow`, and wait for `working`. Run `./attn codex restart`: `./attn codex status` prints `restart    pending, waiting on shared-slow (turn)`, and the band says the restart waits on `shared-slow`, with `codex-updates.restart`. Run the palette's `restart-shared-codex-now`, "Restart shared Codex now": `shared-codex-confirm-dialog` asks `Restart shared Codex now?` and names the running turn. Press `shared-codex-confirm.confirm`, and `restart` goes back to `none`. Repeat with a new `slow` terminal and press `codex-updates.restart`, then the confirmation.
- **Retry a failed start.** Copy `$X/codex` aside and replace it with a script that exits 1 when its first argument is `app-server`. Run `./attn codex restart --now`: `./attn codex status` prints `restart    failed: <its stderr>`, and `codex-updates.text` reads `Codex 1.2.0 didn’t start: … nothing was interrupted.` with `codex-updates.retry`. Run the palette's `retry-shared-codex-restart`, "Retry shared Codex restart": `./attn debug daemon-log --grep 'refused to start'` logs a second refusal. Put the working script back and press `codex-updates.retry`: `restart` reads `none` and the band closes.
- **Install from the palette.** Run `echo 1.0.5 > $X/version` and `echo 1.1.0 > $X/latest`, then start another shared terminal: `./attn codex status` prints `installed  1.0.5` and the band offers 1.1.0. Run the palette's `install-codex-update`, "Install Codex update": `./attn codex status` reaches `installed  1.1.0` and `server  1.1.0`. Press `codex-updates.dismiss-old-tiles`, then `titlebar.notifications`: `notifications.panel` lists `Codex 1.1.0 is available`. Press `notifications.close`.
- **Update across machines.** With a paired outpost and a mock install on each machine, press Install in the band or under the bell. The palette offers "Install Codex update on home", one row per outpost and "Install Codex update on all machines". Choose the outpost and check its tile and `./attn codex status --all`. Only its installed version moves. Open the palette directly after home is current and choose all machines. Each machine runs its own installer. Set one mock to fail and run `./attn codex update --all`. The command names the failure and exits nonzero after reporting both results. Retry with `./attn codex update --machine <name>` and check `./attn codex status --machine <name> --json` for that machine's restart. With a shared terminal on it, `./attn codex restart --machine <name>` requests a restart there.
- **Last tile closes into the ledger.** With the shared tile on screen, press `mod+w` (`mod+shift+w` on Linux). The session the tile showed closes, `./attn session list --closed` lists it, `mod+shift+l` (`mod+alt+l` on Linux) shows it closed in the ledger, and the session's Codex conversation stays archived until someone resumes it from the ledger.
- **The app-server stops.** Close every other shared session, hidden ones included (`wsctl rm-session --id <session>` for each in `./attn session list`): `./attn codex status` prints `server     not running; the next shared Codex terminal starts it`.
- **Proof.** In `$P`, keep each `./attn codex` command with its output and exit code, `./attn session show shared-one` after the switch, `./attn agent peek shared-one` during the approval, `bridge find '{"target":{"key":"codex-updates.text"}}'` at each band stage, and `bridge shot '{"path":"<P>/codex-band.png"}'` with the band showing. Name each file for its way in, such as `codex-band-install.txt`. The `native-codex-shared` scenario runs the switch.

## Contexts

- **Durability across restarts**: the app-server runs as a terminal of its own, so it keeps running through app and daemon restarts, and the terminals reconnect and resume the conversations they show. When Linux's `/tmp` cleanup removes the app-server's socket link, attn keeps reaching the same app-server. If the app-server crashes, its running turns stop. attn starts the app-server again on the next connection, and hidden sessions whose turns stopped go idle.
- **Profiles**: one app-server per profile on each machine. Inside a session, `attn codex` acts on the session's profile. Elsewhere, `attn codex` needs `--profile` when there is more than one profile.
- **Performance and idle cost**: one app-server per profile replaces a Codex process per terminal and uses less memory. With no open shared session and no shared terminal left, the app-server stops.
- **Harnesses**: Codex only. Claude Code has no link, so a second tile on one of its conversations is a second session ([harnesses.md](harnesses.md)).
- **Keyboard and native input**: every band action is also a palette command while that action applies.
- **Compatibility across versions**: a tile started before a restart keeps its older Codex and denies an approval of a kind that Codex does not know. Reload tiles moves the tile to the new Codex. A Codex session an older attn started in a terminal of its own moves onto the app-server at its next reload or launch, resuming its conversation.
- **Flow**: in queue flow a hidden session queues like any other, without a desktop chip, unless "Show hidden sessions in the queue" is off. When the user chooses a hidden session, attn opens it in a tile on the current desktop.

## Tests

- Wire: `native/crates/attn-app/tests/wire/shared_codex.rs` and the hidden-agent tests in `native/crates/attn-app/tests/wire/queue.rs`, `internal/daemon/codex_*_wire_test.go`, `internal/daemon/slow_launch_wire_test.go`.
- Stack: `cmd/attnd/codex_shared_stack_test.go`.
- Scenario: `native-codex-shared`.

## Gotchas

- The shared mock switches on `/new`, `/fork`, `/resume <id>` and `/agents <id>`. A bare `/agents` prints nothing and leaves the terminal on its conversation.
- `latest` comes from the daily `codex doctor` check, so writing `$X/latest` mid-run does not change the latest version. `./attn codex update` installs the new version anyway. To make the band and palette offer an update again, lower `$X/version` instead, as the palette install step does.
- The mock never asks Codex's folder trust question, so you cannot drive the trust answer on the baseline. It needs a real Codex.
- The shared mock app-server imports `ws` from `app/node_modules`. In a fresh worktree run `pnpm --dir app install` first: without it the app-server exits at once, and every shared launch fails with `exited before answering`.
- `attn codex` needs no session, so the recipes run it as `./attn` from the instance shell.
- attn captures Auto-approve when a terminal launches. Turning it off after launch leaves the running Codex on automatic review, and `pending_approval` can lag by about a minute. Disable it before starting the shared terminal, as the recipe and `native-codex-shared` scenario do.
- The baseline's `ATTN_CODEX_EXECUTABLE` points at the mock itself, which cannot update. An update needs the pinned install above, and the daemon and app restarted after the env file exports it. The variable wins over the executable set in Settings.
- The shared mock view does not reconnect after a server restart. On the baseline, an idle restart can leave no running server, so the following `restart --now` refuses. A fresh shared terminal lets that command run independently, but this mock still cannot verify the post-restart conversation check. The recipe keeps that assertion as a failed way in.
- CLI status pads its labels. Match each label and value with any spacing.
- If you switch a new tile before its first prompt, no hidden session is left behind. Send a prompt before `/new`.
- attn writes a new conversation to disk with `thread/inject_items` before its tile shows it, so a slow write delays the conversation's start. `attn debug daemon-log --grep 'shared Codex materialize'` gives each write's `elapsed`, its 60s `deadline` and `outcome` (`ok`, `local_deadline`, `server_error`, `disconnected`, `connection_ended` or `no_connection`). A write that fails or misses the deadline refuses the conversation: a Codex that is starting exits with `thread/start failed during TUI bootstrap`, and a running one reports the error and stays in its conversation. A quiet restart waits for a write and names the terminal as starting. A reload ends the write (`connection_ended`), and the terminal stays on the conversation that its replacement resumes.
- The app-server holds a conversation for about a minute after no terminal shows it. Until then, a Codex run outside attn fails to resume that conversation with `already has an active writer`.
- `attn codex restart --now` stops turns waiting on an approval or a question at once. Use the flag only when the step proves that stop.
- Working but wrong: the band says each stage in one line of text, so read `codex-updates.text` along with the button you press.
