# Queue flow

Attention queue flow brings the user the next agent that needs them and moves them on after each settled turn. An agent that stops or asks with `attn turn open` is owed a turn, ordered with priority turns first and oldest first; users can settle, snooze, mark priority, or let auto-settle close a turn once the agent goes back to work. Runs of an automation whose `join_queue` is off, along with their delegates, wait in the automations queue instead, opened with ⌘⇧J and settled in either flow ([automations.md](automations.md)).

## Sub-features

- `flow-switch`: turn attention queue flow on or off; the sidebar changes shape with the flow ([sidebar.md](sidebar.md)).
- `turn-open`: a turn opens when an agent stops, or when it asks with `attn turn open`.
- `queue-order`: priority turns first, then the oldest; shells, automations queue agents and, while bots are on, bot chats never join the attention queue, while crew members join when `queue_crew_enabled` is on.
- `jump-to-waiting`: open the turn at the head of the attention queue, with an off-screen agent-opened document coming first ([desktops.md](desktops.md)).
- `close-jump`: closing the on-screen agent in attention queue flow advances like `jump-to-waiting` (or like `run-settle` for an automations queue agent), unless Triggers keeps focus put.
- `walk`: step through the attention queue's agents in order: turns, then working agents, then snoozed ones.
- `settle`: close a turn, or close an agent the attention supervisor marked finished (`supervisor-finished`), and move on to the next turn or home.
- `run-settle`: close an automations queue turn in either flow; attention queue flow then moves to the next automations turn, the attention queue, or home, while desktop flow stays put ([automations.md](automations.md)).
- `settle-move-on`: in attention queue flow, pressing ⌘⇧E on an agent that is owed no turn and is not marked finished moves on to the next waiting agent or home.
- `auto-settle`: close a turn once the user steered the agent and it kept working, after a visible countdown.
- `countdown-cancel`: stop the countdown and keep the turn; a second press lets the turn auto-settle again.
- `snooze`: put an agent off until a set time and move on.
- `unsnooze`: end a snooze early so the agent's turn returns at the back of the attention queue.
- `priority`: mark an agent so its turns go first.
- `quiet-notifications`: on by default; notification runs open no turn on stop unless the agent calls `attn turn open`, while turns from user input or quick capture stay owed through later notification runs.
- `supervisor-opens`: when `attention_supervisor` is on, the attention supervisor opens a turn for a quietly stopped agent whose verdict says it needs you, without settling or overriding an owed turn.
- `supervisor-notices`: before interrupting you, the attention supervisor messages a waiting agent or its live dispatcher first and opens a turn only if they stay silent or keep waiting.
- `supervisor-finished`: marks a finished agent so settling it closes the session (offering Resume in [ledger.md](ledger.md)), and automatically closes a finished delegate whose watched stake is already closed.
- `fast-run-replay`: with `state_replay_enabled` on, a brief agent run that starts and ends between state checks still opens a turn, delivers inbox mail, and records the run without affecting shells.
- `turn-guidance`: what attn tells its agents about turns.
- `brout-endpoint`: serves a local decision API at `brout.listen` on every machine while routing entries are configured, forwarding outpost requests to the home and reporting status in `brout.state`.

## How to get to it

### People

- **Keys** (`native/crates/attn-app/src/keymap.rs`):
  - ⌘J (`session.jumpToWaiting`) opens the head of the attention queue (or an off-screen agent-opened document first; [desktops.md](desktops.md)), and ⌘⇧J (`session.nextRun`) opens the oldest automations queue turn ([automations.md](automations.md)).
  - ⌘↑ (`session.prev`) and ⌘↓ (`session.next`) walk the attention queue in order, wrapping (see [desktops.md](desktops.md) in desktop flow).
  - ⌘⇧E (`session.settle`) settles the focused queue row or on-screen agent (or closes one marked finished); in desktop flow it settles only automations queue turns, and in attention queue flow on an agent without a turn or snooze it moves to the queue head or home.
  - ⌘⇧S (`session.snooze`) opens the snooze menu, and ⌘⇧I (`session.priority`) toggles priority on the focused queue row or on-screen agent.
  - ⌘. (`session.cancelCountdown`) stops a countdown or keeps the next turn; on macOS it arrives via File → "Stop Countdown" (`native/crates/attn-app/src/lib.rs`).
- **Palette** (`native/crates/attn-app/src/palette/commands.rs`): `toggle-queue-mode` ("Turn on the agent queue" / "Turn off the agent queue"), `jump-to-waiting` ("Jump to the oldest turn"), `next-run-needing-you` ([automations.md](automations.md)), `settle-active-session` ("Settle this agent"), `snooze-active-session` ("Snooze this agent…"), `unsnooze-active-session` ("Unsnooze this agent"), `toggle-session-priority` ("Mark as priority" / "Clear priority"), `toggle-auto-settle` ("Turn on auto-settle"), and `toggle-crew-queue` ("Put the crew in the queue", [crew.md](crew.md)). In the agent palette, ⌘⇧E, ⌘⇧I, and ⌘⇧S act on the highlighted agent ([palette.md](palette.md)).
- **Title bar** (`native/crates/attn-app/src/title_bar.rs`): `titlebar.flow` ("Switch to queue flow" / "Switch to desktop flow").
- **Attention queue sidebar** (`sidebar.queue`, `native/crates/attn-app/src/sidebar/queue_view.rs`):
  - "N waiting" header `queue.waiting-head` inside `queue.waiting-well` (opens the oldest listed turn; respects role chips, [sidebar.md](sidebar.md)).
  - Banded rows `queue-turn.<session>` (hover ✓ `queue-turn.<session>.settle` "Settle <name>" and ☾ `queue-turn.<session>.snooze`), `queue-settled.<session>`, and `queue-snoozed.<session>` (↩ `queue-snoozed.<session>.unsnooze`), toggled by `queue.agents-toggle` (inline counts `queue.agents-counts`).
  - Row actions menu `<row>.actions` (`native/crates/attn-app/src/sidebar/session_menu.rs`): `session.menu.priority` ("Mark priority" / "Unmark priority").
  - Automations rows while owed: `queue-run.<run>.settle` under `queue.runs` in attention queue flow, or `sidebar.session.<run>.settle` under `sidebar.automations.section` or its desktop in desktop flow (`native/crates/attn-app/src/sidebar/mod.rs`).
- **Snooze menu** (`snooze.menu.snooze-menu`, `native/crates/attn-app/src/sidebar/snooze.rs`): `snooze.menu.snooze.<id>` (`30m`, `1h`, `2h`, `4h`, `8h`, `tomorrow`, `saturday`, `monday`) and "Wait until…" (`snooze.menu.wait`, `snooze.menu.wait.<id>`, [garden.md](garden.md)).
- **Tile header**: countdown chip `tile.<pane>.settling` (`SETTLING…` / "Keep this turn", `TURN KEPT` after cancel, `native/crates/attn-app/src/desktop/view.rs`; queue rows show `<row>.settling`), and supervisor verdict chip `tile.<pane>.verdict` (verdict label or "needs you" / "finished", with tooltip reason and "Opened by the supervisor" / "Settle closes it", `native/crates/attn-app/src/desktop/verdict.rs`).
- **Settings**:
  - **Settings → Attention queue** (`settings.nav.hygiene`, `native/crates/attn-app/src/settings/hygiene.rs`): `settings.switch.auto_settle_enabled`, `settings.setting.auto_settle_arm_seconds`, `settings.setting.auto_settle_countdown_seconds`, "Quiet notifications in the queue" (`settings.switch.queue_quiet_notifications`), "Put the crew in the queue" (`settings.switch.queue_crew_enabled`), and "Show hidden sessions in the queue" ([shared-codex.md](shared-codex.md)).
  - **Settings → Decision** (`native/crates/attn-app/src/settings/brout.rs`, shown while `attention_supervisor` is on): routing list (reorder, add, remove, last test), **Test all**, providers editor (name, protocol, base URL, API key, headers), **Import config.toml…**, `settings.brout.secrets`, and `settings.brout.state`; **Settings → Experimental** shows `settings.brout.decides` under the attention supervisor switch.
- **Other surfaces**: Asks view "Snooze" / "Unsnooze" and `s` key ([asks.md](asks.md)); Home screen "Your turn", snoozed list, and "All settled" ([home.md](home.md)).
- **Where people see what agents do**: waiting count, turn ages, priority flag, tile countdown, supervisor verdict chip, and row order.
- **Their own shell**: `attn settings set queue_mode_enabled true`, `attn brout`, and the `attn session` verbs below.

### Agents

- `attn turn open|settle` and MCP tools `turn_open`, `turn_settle` (`internal/catalog/content/turn.yaml`): open a turn for the calling session (on stop if working) or settle one the session opened itself.
- `attn session snooze <id>... --until <when>`, `attn session unsnooze <id>...`, and `attn session priority on|off [--session <id>]`, plus MCP tools `session_snooze`, `session_unsnooze`, and `session_priority` (`rust/attnd/src/conversations/commands_session.rs`): a session may snooze itself and its downstream delegates (the chief may snooze any agent in the profile); `--until` accepts an RFC3339 instant, positive duration (`30m`, `1h`), or `tomorrow`, `saturday`, `monday` (09:00 local).
- Reads: `attn state explain <id>` (`latest verdict:` line, `rust/attnd/src/monitor/trace.rs`), `attn agent list` (`owed` in `TURN`, `cli/attn/src/commands/agent/`), and `attn session list --tree` (`owed` / `snoozed until <instant>`, `rust/attnd/src/conversations/commands_session_tree.rs`).
- Settings via `attn settings` ([settings.md](settings.md), `internal/setting/settings.go`): `queue_mode_enabled`, `queue_crew_enabled`, `queue_show_hidden_sessions`, `queue_quiet_notifications`, `auto_settle_enabled`, `auto_settle_arm_seconds`, `auto_settle_countdown_seconds`, `attention_supervisor`, `state_replay_enabled`, `brout.listen`, `brout.state`, and read-only `brout.config`, `brout.secrets`.
- Decision config: `attn brout show`, `attn brout apply <file|->`, and `attn brout test [model]` (`internal/catalog/content/brout.yaml`).
- Local decision HTTP API at `brout.listen` (`rust/attnd/src/home/brout.rs`): `POST /v1/systemone` and `GET /v1/models` for programs on any attn machine.
- `attn callout` anchor `queue` ([callouts.md](callouts.md)).
- Prompts: `attn turn --help` (`internal/catalog/content/turn.yaml`), supervisor notices `attention/wait-check`, `attention/finished-check`, `attention/delegate-check` (`internal/prompts/content/attention/`, shown by `attn agent inbox`), quiet inbox note (`internal/prompts/content/session/inbox-quiet.md`), and orchestration guidance (`internal/prompts/content/skills/attn-workflow/references/orchestration.md`).

### Triggers

- A turn opens when an agent enters waiting, idle, needs approval, or unknown (shells never queue); with quiet notifications on, a notification run opens a turn only for approval, unknown, error, or `attn turn open` (`rust/attn-harness/src/attention/turn.rs`).
- With `attention_supervisor` on, the supervisor checks quietly stopped agents (15 min after stop), long background waits or working agents (20 min, 60 min, and 4 h), relevant seed/wait/delegate changes, and unjudged stops at daemon start, sending notices to the agent or live dispatcher before opening a turn or marking an agent finished; crew members and bots are skipped, and singleton scheduled automations are never marked finished unless replaced (`rust/attnd/src/monitor/attention/checkpoints.rs`). Inspect activity with `attn debug attention` and `attn debug daemon-log --grep attention`.
- A snooze ends at its deadline (opening the turn again if stopped) or immediately when the agent exits or turns unknown (`rust/attn-session-monitor/src/turns.rs`).
- Auto-settle arms after the arm delay once user input sets the agent working, counts down (pausing until five quiet seconds after typing or pointer movement), and settles the turn (`rust/attn-session-monitor/src/autosettle.rs`).
- When the on-screen agent's turn closes (not by the agent itself or while offline) and no user navigation is under way, attention queue flow moves to the next owed turn (priority first, or the next automations queue turn first for automations runs) or home with "Take me to the next agent that needs you" checked (`native/crates/attn-app/src/sidebar/queue.rs`).
- Closing the on-screen agent in attention queue flow (⌘W, tile close ending the session, or row "Close session") advances like ⌘J (or `run-settle` for automations queue runs), unless nobody waits, another tile shows the agent, the close is refused, or the close came from the CLI (`native/crates/attn-app/src/sidebar/actions.rs`).

## Driving it

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says, then `bridge wait '{"target":{"key":"sidebar"}}'`. On Linux, run every command that reaches the app inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'`. The chords below are the macOS ones. On Linux, the keys are those under Contexts, and the palette is `mod+alt+k`. The baseline starts in desktop flow with auto-settle off.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-queue.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Make two agent folders with `A=$(mktemp -d /tmp/drive-attn-queue-a.XXXX) && echo "export A=$A" >> $DRIVE_ENV` and `B=$(mktemp -d /tmp/drive-attn-queue-b.XXXX) && echo "export B=$B" >> $DRIVE_ENV`. Save this fixture as `$A/.attn-mock-agent.json`:

```json
{"version": 1, "turns": [
  {"includes": "question", "actions": [{"type": "reply", "text": "Which option do you want?"}]},
  {"includes": "longrun", "actions": [{"type": "delay", "ms": 40000}, {"type": "reply", "text": "long run done"}]},
  {"includes": "settleturn", "actions": [{"type": "attn", "args": ["turn", "settle"]}, {"type": "delay", "ms": 15000}]},
  {"includes": "selfsnooze", "actions": [{"type": "attn", "args": ["session", "snooze", "queue-a", "--until", "1h"]}]},
  {"includes": "selfwake", "actions": [{"type": "attn", "args": ["session", "unsnooze", "queue-a"]}]},
  {"includes": "markpeer", "actions": [{"type": "attn", "args": ["session", "priority", "on", "--session", "queue-b"]}]},
  {"includes": "unread items", "actions": [
    {"type": "attn", "args": ["agent", "inbox"]},
    {"type": "attn", "args": ["turn", "open"]}]}
]}
```

- Save this fixture as `$B/.attn-mock-agent.json`:

```json
{"version": 1, "turns": [
  {"includes": "question", "actions": [{"type": "reply", "text": "Which option do you want?"}]},
  {"includes": "longrun", "actions": [{"type": "delay", "ms": 40000}, {"type": "reply", "text": "long run done"}]},
  {"includes": "settleturn", "actions": [{"type": "attn", "args": ["turn", "settle"]}]},
  {"includes": "snoozepeer", "actions": [{"type": "attn", "args": ["session", "snooze", "queue-a", "--until", "1h"]}]},
  {"includes": "unread items", "actions": [{"type": "attn", "args": ["agent", "inbox"]}]}
]}
```

- Start the agents in order. Run `wsctl add-session --cwd $A --agent claude --label queue-a --id queue-a`, re-read `./attn agent list` until `queue-a` shows `owed`, then do the same with `$B`, `queue-b` and `queue-b`. The wait makes `queue-a` the older turn. `<terminal-a>` and `<terminal-b>` are their terminal ids from `wsctl list`.
- Get an automation run that is owed a turn. Make a run folder with `R=$(mktemp -d /tmp/drive-attn-queue-run.XXXX) && echo "export R=$R" >> $DRIVE_ENV`, save `{"version": 1, "turns": [{"includes": "question", "actions": [{"type": "reply", "text": "Which option do you want?"}]}]}` as `$R/.attn-mock-agent.json`, and write and apply a manual automation that starts its runs there, with the paths filled in:

```bash
cat > $P/run.yaml <<EOF
api_version: attn.dev/automations/v1alpha1
name: Queue run
trigger:
  type: manual
prompt: |
  Ask the user a question.
launch:
  driver: codex
  model: mock-agent-1
  executable: $ATTN_CODEX_EXECUTABLE
join_queue: false
location:
  type: directory
  path: $R
EOF
./attn automation apply --file $P/run.yaml --launch-desktop own --desktop-name "Queue runs"
```

  `<automation-id>` is the `id` that `./attn automation apply` prints. Run `./attn automation run <automation-id>`, then re-read `./attn automation runs <automation-id>` until the run is `delivered` with a `session_id`. That id is `<run>`. Then re-read `./attn agent peek <run>` until it shows `turn: owed to this session`. `<terminal-run>` is the run's terminal id from `wsctl list`.

`bridge state '{"of":"window"}'` names the agent on screen in `on_screen`, and `null` at home. `<pane-b>` is the `pane_id` of `queue-b`'s pane in `bridge state '{"of":"desktops","includes":"queue-b"}'`. To open the palette, press `mod+shift+k`, type the command's title and press `Enter` once `palette.row.command:<id>` shows. A row's buttons show only while the pointer is on the row, so hover the row before you press one, as the Gotchas say.

- **Turns open in any flow.** Each agent stops after booting. `./attn agent list` shows `owed` in the TURN column for both, and `bridge find '{"target":{"key":"sidebar.queue"}}'` finds nothing: desktop flow tracks the turns but shows no queue.
- **In desktop flow, ⌘⇧E settles only a run.** Press `sidebar.session.queue-a`, then `mod+shift+e`: `./attn agent list` still shows `queue-a` owed. Show the run with `mod+shift+j` ([automations.md](automations.md)): `on_screen` is `<run>`. Press `mod+shift+e` again: `./attn agent peek <run>` no longer shows `turn: owed to this session`, and `on_screen` is still `<run>`. Settling a run never moves the user.
- **Settle a run from the palette in desktop flow.** Run `wsctl input --id <terminal-run> --text "question" --enter` and re-read `./attn agent peek <run>` until it shows `turn: owed to this session`. With `<run>` still on screen, run the palette's `settle-active-session`, "Settle this agent": peek no longer shows the turn line.
- **Settle a run from its sidebar row in desktop flow.** Get `<run>` owed a turn again as in the last step. Run `bridge press '{"target":{"key":"sidebar.session.<run>.settle"}}'`: peek no longer shows the turn line, and `sidebar.session.<run>.settle` goes.
- **Turn queue flow on from the palette.** Run the palette's `toggle-queue-mode`, "Turn on the agent queue". `./attn settings get queue_mode_enabled` prints `true`, `bridge wait '{"target":{"key":"sidebar.queue"}}'` answers, and `bridge tree` holds `queue-turn.queue-a` before `queue-turn.queue-b`. Neither agent shows anywhere else in the sidebar.
- **Switch with the title bar's button, and from the shell.** Run `bridge press '{"target":{"key":"titlebar.flow"}}'`: `./attn settings get queue_mode_enabled` prints `false` and `sidebar.queue` goes away. Press it again: `true`. Run `./attn settings set queue_mode_enabled false`: `bridge wait '{"target":{"key":"sidebar.queue"},"gone":true}'` answers. Run `./attn settings set queue_mode_enabled true`: `sidebar.queue` comes back.
- **Jump to the head of the queue.** Press `mod+j`: `bridge state '{"of":"window","expect":{"on_screen":"queue-a"}}'` answers. Go home with `mod+shift+h` ([home.md](home.md)) and run `bridge press '{"target":{"key":"queue.waiting-head"}}'`: `queue-a` again. Go home again and run the palette's `jump-to-waiting`, "Jump to the oldest turn": `queue-a` again.
- **Walk the queue.** Go home, then press `mod+down`: `queue-a`. Again: `queue-b`. Again: it wraps to `queue-a`. `mod+up`: `queue-b`. Go home and press `mod+up`: it starts at the last row, `queue-b`.
- **A row opens its agent.** Run `bridge press '{"target":{"key":"queue-turn.queue-a"}}'`: `on_screen` is `queue-a`.
- **Settle with the key.** With `queue-a` on screen, press `mod+shift+e`. `./attn agent list` shows `-` for `queue-a`, `on_screen` is `queue-b`, and `bridge wait '{"target":{"key":"queue-turn.queue-a"},"gone":true}'` answers.
- **⌘⇧E without a turn moves the user on.** Press `queue.agents-toggle` to open the agent list, press `queue-settled.queue-a`, which is owed nothing now, and press `queue.agents-toggle` again. Press `mod+shift+e`: `./attn agent list` still shows `-` for `queue-a` and `owed` for `queue-b`, and `on_screen` is `queue-b`, the head of the queue.
- **Settle a run from the queue sidebar.** Run `wsctl input --id <terminal-run> --text "question" --enter` and re-read `./attn agent peek <run>` until it shows `turn: owed to this session`. `bridge tree` still holds only `queue-turn.queue-b`: the run waits in the automations queue. `mod+j` opens `queue-b`, never the run. Show the run with `mod+shift+j`: `queue-run.<run>` shows directly under `queue.runs`. Run `bridge hover '{"target":{"key":"queue-run.<run>"}}'`, then `bridge press '{"target":{"key":"queue-run.<run>.settle"}}'`: peek no longer shows the turn line, and `on_screen` is `queue-b`, the queue's oldest turn, because the automations queue owes nothing more.
- **A new turn goes to the back.** Run `wsctl input --id <terminal-a> --text "question" --enter` and re-read `./attn agent list` until `queue-a` is `owed`: `bridge tree` holds `queue-turn.queue-b` before `queue-turn.queue-a`.
- **Priority from the shell and the key.** Run `./attn session priority on --session queue-a`: it prints `queue-a priority on`, and `queue-turn.queue-a` now comes first. Press `queue-turn.queue-a` and `mod+shift+i`: in `wsctl list`, `queue-a` no longer has `"priority": true`, and `queue-turn.queue-b` comes first again.
- **Priority from the row menu and the palette.** Run `bridge press '{"target":{"key":"queue-turn.queue-a.actions"}}'`, then `session.menu.priority`, "Mark priority": `queue-turn.queue-a` comes first and `wsctl list` shows `"priority": true`. With `queue-a` on screen, run the palette's `toggle-session-priority`, "Clear priority": `queue-turn.queue-b` comes first again. Run it again, now "Mark as priority": `wsctl list` shows `"priority": true`. Press `queue-turn.queue-a.actions`: `bridge find '{"target":{"key":"session.menu.priority"}}'` reads "Unmark priority". Press it: `queue-a` no longer has `"priority": true`.
- **Walk the rows and act on the focused one.** With `queue-a` on screen and both agents owed, press `mod+shift+a` to open the agent list, whose filter takes the keyboard. Press `down`: `bridge tree` shows the list `sidebar.queue` focused and `queue-turn.queue-b`, the first row since `queue-a` went to the back, selected. Press `mod+shift+i`: `wsctl list` shows `"priority": true` on `queue-b` and not on `queue-a`, and `on_screen` is still `queue-a`. Press it again to clear it. Press `mod+shift+s`: `bridge find '{"target":{"role":"menu","name":"Snooze queue-b"}}'` answers. Press `escape`: the menu closes, and the list holds the keyboard again with `queue-turn.queue-b` selected. Press `enter`: `on_screen` is `queue-b`. Press `mod+shift+a` to close the list, then run `bridge press '{"target":{"key":"queue-turn.queue-a"}}'`: `on_screen` is `queue-a` again.
- **Snooze with the key.** With `queue-a` on screen, press `mod+shift+s`: `bridge wait '{"target":{"key":"snooze.menu.snooze-menu"}}'` answers, and `bridge tree` shows its first choice, `snooze.menu.snooze.30m` ("For 30 minutes"), focused. Press `Enter`. `./attn session list --tree` shows `queue-a` snoozed half an hour ahead, `on_screen` is `queue-b`, and `queue-snoozed.queue-a` shows once the agent list is open (`bridge press '{"target":{"key":"queue.agents-toggle"}}'`).
- **Unsnooze from the palette.** With the agent list open, press `queue-snoozed.queue-a` to put it on screen, then run the palette's `unsnooze-active-session`, "Unsnooze this agent". `./attn session list --tree` shows `owed` for `queue-a`.
- **Snooze from the palette.** Press `queue-turn.queue-b`, then run the palette's `snooze-active-session`, "Snooze this agent…": `snooze.menu.snooze-menu` answers with `snooze.menu.snooze.30m` focused. Press `Escape`: `./attn session list --tree` shows no snooze for `queue-b`.
- **Snooze from the row, unsnooze from the agent list.** Run `bridge press '{"target":{"key":"queue-turn.queue-b.snooze"}}'`: the snooze menu opens on `snooze.menu.snooze.30m`. Press `down` and `Enter`: the tree shows `queue-b` snoozed an hour ahead. With the agent list open, run `bridge press '{"target":{"key":"queue-snoozed.queue-b.unsnooze"}}'`: the tree shows `owed` again. Press `queue.agents-toggle` to close the agent list.
- **Snooze and unsnooze from the shell.** `./attn session snooze queue-b --until 1h` prints `queue-b snoozed until <instant>` and exits 0. `./attn session unsnooze queue-b` prints `queue-b unsnoozed`. `--until 30m`, `tomorrow`, `saturday` and `monday` each print their deadline: the last three at 09:00 local, and `saturday` on a Saturday is the next one.
- **Every snooze choice.** For each of `2h`, `4h`, `8h`, `tomorrow`, `saturday` and `monday`: with `queue-b` on screen, press `mod+shift+s`, press `snooze.menu.snooze.<choice>`, read the deadline in `./attn session list --tree`, then `./attn session unsnooze queue-b`. Each choice's label shows the time that choice snoozes the agent until.
- **Settle from the row and the palette, and land home.** Run `bridge press '{"target":{"key":"queue-turn.queue-a.settle"}}'`: `./attn agent list` shows `-` for `queue-a`. With `queue-b` on screen, run the palette's `settle-active-session`, "Settle this agent". Nothing is owed now, so the app lands home: `bridge state '{"of":"window","expect":{"view":"Home"}}'` answers, `bridge wait '{"target":{"key":"home.all-settled"}}'` answers, and `bridge tree` shows `home.follow` checked. Open the agent list, press `queue-settled.queue-b`, close the list and press `mod+shift+e`: nothing is settled, and with no turn left the app goes home again with `home.follow` checked.
- **The next turn comes to the user.** Run `wsctl input --id <terminal-b> --text "question" --enter`. When `queue-b` stops, home's follow setting takes the user to `queue-b`: `on_screen` is `queue-b`.
- **An agent cannot settle a turn it is owed.** Run `wsctl input --id <terminal-b> --text "settleturn" --enter`. Re-read `./attn agent peek queue-b` until it shows `mock agent error: attn turn settle failed`. The daemon's refusal follows and ends with `only the user settles it`, which can wrap onto the next line. `./attn agent list` still shows `queue-b` owed.
- **The collapsed bar.** Press `mod+b`: `bridge wait '{"target":{"key":"queue-bar.pill"}}'` answers with a name that starts with "<n> waiting", the number of turns waiting. Press `mod+b` again: `sidebar.queue` comes back.
- **Auto-settle from Settings, and the countdown.** Run `./attn settings set auto_settle_arm_seconds 5` and `./attn settings set auto_settle_countdown_seconds 60`. Each prints `<key> = <value>`. Open Settings with `mod+,`, press `settings.nav.hygiene`, then `settings.switch.auto_settle_enabled`: `./attn settings get auto_settle_enabled` prints `true`. Close Settings with `Escape`. With `queue-b` on screen and owed, run `wsctl input --id <terminal-b> --text "longrun"`, then `wsctl input --id <terminal-b> --enter`. Re-read `wsctl list` until `queue-b` carries `auto_settle_fires_at` (the countdown starts after the 5 second arm delay), and `bridge wait '{"target":{"key":"tile.<pane-b>.settling"}}'` answers, named "Keep this turn" and reading `SETTLING…`.
- **Stop the countdown.** Press `mod+.`. On macOS press the real ⌘. too, which reaches the app through its Stop Countdown menu item. `auto_settle_fires_at` leaves `queue-b` in `wsctl list`, `tile.<pane-b>.settling` reads `TURN KEPT`, named "Turn kept; undo to let it auto-settle again", and `./attn agent list` still shows `queue-b` owed. Press `mod+.` again: `SETTLING…` comes back after the 5 second arm delay.
- **The countdown off screen.** While the countdown runs, go home with `mod+shift+h`: `bridge wait '{"target":{"key":"queue-turn.queue-b.settling"}}'` answers, named "Settling". Open `queue-b` again.
- **Let it settle.** Re-read `./attn agent peek queue-b` until it shows `long run done`, with a 60 second deadline. Run `./attn settings set auto_settle_countdown_seconds 3` and send `longrun` to `queue-b` again as two inputs. Re-read `./attn agent list` until `queue-b` shows `-` with `working` in its STATE column: the turn closed while the agent works, after the 5 second arm delay and the 3 second countdown. The app moves off `queue-b`, to the next owed turn or home. The turn opens again when the run ends, as any stop does.
- **Turn auto-settle off from the palette.** Run the palette's `toggle-auto-settle`, "Turn off auto-settle": `./attn settings get auto_settle_enabled` prints `false`.
- **Agents use the session verbs.** Re-read `./attn agent list` until `queue-b` shows `owed` again. The long run has ended by then. Press `queue-turn.queue-b.settle`. Run `wsctl input --id <terminal-b> --text "snoozepeer" --enter`: `queue-b` tries to snooze `queue-a`, which is outside its delegation chain. Re-read `./attn agent peek queue-b` until it shows `mock agent error: attn session snooze queue-a`, and `./attn session list --tree` shows `queue-a` without a snooze. Run `wsctl input --id <terminal-a> --text "selfsnooze" --enter`: the tree shows `queue-a` with `snoozed until <instant>` an hour ahead. Run `wsctl input --id <terminal-a> --text "selfwake" --enter`: peek shows `queue-a unsnoozed`, and when the agent stops the tree shows `owed` for `queue-a`. Run `wsctl input --id <terminal-a> --text "markpeer" --enter`: peek shows `queue-b priority on` and `wsctl list` shows `"priority": true` on `queue-b`. Clear it with `./attn session priority off --session queue-b`.
- **Quiet notifications, and an agent that opens its own turn.** Press `queue-turn.queue-a.settle` and `queue-turn.queue-b.settle` for any agent still owed. Open Settings and press `settings.nav.hygiene`. The switch `settings.switch.queue_quiet_notifications` starts on, while `./attn settings get queue_quiet_notifications` prints nothing, since no value is stored. Press the switch: the setting prints `false`. Press it again: the setting prints `true`. Close Settings with `Escape`. Send each agent a message from the other: `./attn agent msg queue-a "status?" --source-session queue-b` and `./attn agent msg queue-b "status?" --source-session queue-a`. Each agent gets its ring 30 seconds after the last input into its terminal and reads its inbox. Re-read `./attn agent peek queue-a` until it shows the quiet note starting `attn started this run to deliver these items`, then `Your turn opens when you stop`, each wrapped across lines, with a 90 second deadline. `./attn agent list` shows `queue-a` owed. `queue-b` reads the same note but asks for nothing, so it stays at `-`. `./attn turn --help` prints `usage: attn turn open` and exits 0.
- **An agent settles a turn it opened.** `queue-a` opened its own turn in the last step. Run `wsctl input --id <terminal-a> --text "settleturn" --enter`. Re-read `./attn agent peek queue-a` until it shows `Your turn is settled`. While the 15 second hold in its fixture runs, `./attn agent list` shows `-` with `working` for `queue-a`. When the run ends, attn opens a new turn at the stop, because the user started the run, and the list shows `owed` again.
- **A snooze ends at its deadline.** With both agents owed, run `./attn session snooze queue-a queue-b --until <instant>`, an RFC3339 instant 15 seconds ahead (`date -u -v+15S +%FT%TZ`): it prints a line for each and exits 0, and `./attn agent list` shows `-` for both. Re-read `./attn session list --tree` until neither shows `snoozed`: both show `owed` from the deadline on.
- **Auto-settle from the palette, the Settings fields and the tile header.** Run the palette's `toggle-auto-settle`, "Turn on auto-settle": `./attn settings get auto_settle_enabled` prints `true`. Open Settings with `mod+,`. If the search still holds text, clear it. Press `settings.nav.hygiene`, then `settings.setting.auto_settle_arm_seconds`, press `mod+a`, type `6` and press `Enter`: `./attn settings get auto_settle_arm_seconds` prints `6`. Do the same in `settings.setting.auto_settle_countdown_seconds` with `60`, then close Settings with `Escape`. With `queue-b` owed and on screen, send `longrun` as two inputs and wait for `tile.<pane-b>.settling`. Run `wsctl input --id <terminal-b> --text "x"`: the chip reads `SETTLING PAUSED` and `auto_settle_fires_at` leaves `queue-b`. After five quiet seconds, the chip reads `SETTLING…` again. Press `tile.<pane-b>.settling`: it reads `TURN KEPT`, `auto_settle_fires_at` is gone and `queue-b` stays owed. Press it again: `SETTLING…` comes back after the arm delay. Run `./attn settings set auto_settle_enabled false`. Restore the defaults with `./attn settings set auto_settle_arm_seconds ""` and the same for `auto_settle_countdown_seconds`.
- **An agent that exits ends its own snooze.** Make a folder `C` whose fixture is `{"version": 1, "turns": [{"includes": "exitnow", "actions": [{"type": "exec", "cmd": "sh", "args": ["-c", "kill -TERM $PPID"]}]}]}`. The fixture makes the mock end itself. Start it as `queue-c` and wait for `owed`, run `./attn session snooze queue-c --until 1h`, then `wsctl input --id <terminal-c> --text "exitnow" --enter`. Re-read the tree until `queue-c` shows `owed` without a snooze. `./attn agent peek queue-c` shows `state: idle (process_exited)` and `turn: owed to this session`.
- **Close from the row menu moves on.** With `queue-c` owed, press `queue-turn.queue-c` to open it. Run `bridge press '{"target":{"key":"queue-turn.queue-c.actions"}}'` and `bridge press '{"target":{"key":"session.menu.close"}}'`: `queue-c` leaves `./attn agent list` and `on_screen` is the head of the queue, or home when nobody waits.
- **The queue's settings and the callout anchor.** `./attn settings get` reads each of `queue_mode_enabled`, `queue_crew_enabled`, `queue_show_hidden_sessions`, `queue_quiet_notifications`, `auto_settle_enabled`, `auto_settle_arm_seconds` and `auto_settle_countdown_seconds`. Set `queue_crew_enabled` to `true` and back to `false`, and `queue_show_hidden_sessions` and `queue_quiet_notifications` to `false` and back to `true`. In queue flow, `./attn callout anchors --session queue-a` lists `queue  on screen  The waiting-turns card in queue flow`, and `./attn callout show --session queue-a queue "Waiting turns come first"` prints `showing a callout with 1 step` and the callout points at the waiting card. Press `Escape`.
- **What agents read about turns.** `./attn prompts render attn-workflow-skill orchestration` includes `attn turn open`, and `./attn prompts render session inbox-quiet` prints the note that starts `attn started this run to deliver these items`.
- **Turn queue flow off from the palette. An agent's turn verbs still work.** Run the palette's `toggle-queue-mode`, "Turn off the agent queue": `./attn settings get queue_mode_enabled` prints `false` and `sidebar.queue` goes away. Run `wsctl input --id <terminal-a> --text "unread items" --enter`: the fixture's `attn turn open` prints `Your turn opens when you stop; it then shows in the user's queue and notifies their phone, if they use them.` After it stops, `./attn agent list` shows `owed`, and `wsctl input --id <terminal-a> --text "settleturn" --enter` makes `attn turn settle` print `Your turn is settled.`
- **Proof.** In `$P`, keep each `./attn` and `wsctl` command's output and exit code. Also keep `./attn agent list` and `./attn session list --tree` after each settle, snooze and unsnooze, `./attn agent peek <run>` after each settle of the run, `bridge state '{"of":"window"}'` after each step that moves the user, `bridge tree` after each step that changes the queue's order, `wsctl list` while the countdown runs and after ⌘., and `./attn agent peek` for both agents after the refused settle, after the session verbs and after the rings. Capture `bridge shot '{"path":"<P>/queue-sidebar.png"}'` with two turns waiting, and `<P>/countdown.png` while the tile shows `SETTLING…`, with `<P>` written out. Name each file after the way in, such as `queue-settle-key-agents.txt`. The `native-agent-queue` scenario runs the order, row, settle, bar, snooze-to-home and wake steps.

## Contexts

- **Durability across restarts**: turns, settles, snoozes, priority flags, agent turn requests, supervisor verdicts, finished marks, and pending wait or delegate answer deadlines survive daemon restarts; previously judged stops are not re-evaluated, so settled turns do not open again, and snoozes still expire at their deadlines.
- **Linux**: `session.jumpToWaiting` is Ctrl+Shift+J, `session.nextRun` is Ctrl+Alt+J, `session.prev` and `session.next` are Ctrl+Shift+PageUp and Ctrl+Shift+PageDown, `session.settle` is Ctrl+Alt+E, `session.snooze` is Ctrl+Alt+S, `session.priority` is Ctrl+Alt+I, and `session.cancelCountdown` is Ctrl+Shift+. (with no native menu intercepting it). `attn turn` and `attn session` work the same.
- **Outposts**: an agent whose outpost is offline is excluded from the waiting count, has no settle or snooze in the app, and is skipped when advancing; its countdown shows "Settling paused while the host is unreachable".
- **Profiles**: each profile's attention queue lists only its own agents, and only that profile's chief may snooze any of them. Attention queue flow itself is shared across all profiles.
- **Performance and idle cost**: turn ages tick every 30 seconds, and the countdown bar animates only while a countdown runs. When changing rendering, check for idle repaints with `docs/internal/perf-testing.md`.
- **Harnesses**: turns open from the state attn reads for each harness ([agent-state.md](agent-state.md)). `attn turn` and `attn session` work identically across Claude Code, Codex, and plugin harnesses; shells never queue.
- **Keyboard and native input**: ⌘J, ⌘↑, ⌘↓, ⌘⇧E, ⌘⇧S, ⌘⇧I, and ⌘. reach every action (in non-terminal text fields, ⌘↑/⌘↓ stay with the field; on macOS, ⌘. arrives through File → "Stop Countdown"). While the snooze menu is open, arrows and Enter choose, Escape restores focus, and app shortcuts and the palette pause. With the agent list open, ↓/↑ walk rows and ⌘⇧E, ⌘⇧S, and ⌘⇧I act on the selected row.
- **Compatibility across versions**: snoozes written in the old encoding still expire, store migrations preserve turn stamps and snooze deadlines, and the flow remains stored under `queue_mode_enabled`.
- **Flow**: with attention queue flow off, turns are still tracked (`./attn agent list` shows `owed`, and `attn turn open` still pushes to a paired phone), the sidebar shows desktops, and ⌘↑/⌘↓ step desktops ([desktops.md](desktops.md)). ⌘⇧S and snooze/unsnooze palette commands disappear; ⌘⇧E, "Settle this agent", and sidebar ✓ settle only automations queue turns. ⌘J opens the longest-waiting non-automations agent (waiting, needs approval, or unknown—never idle).

## Tests

- Wire: `native/crates/attn-app/tests/wire/queue.rs`, `internal/daemon/auto_settle_wire_test.go`, `internal/daemon/snooze_wire_test.go`, `internal/daemon/snooze_cli_wire_test.go`, `internal/daemon/quiet_notifications_wire_test.go`, `internal/daemon/attention_supervisor_wire_test.go`, `internal/daemon/attention_actions_wire_test.go`, `internal/daemon/attention_notices_wire_test.go`, `internal/daemon/brout_wire_test.go`, `internal/daemon/brout_endpoint_wire_test.go`, `native/crates/attn-app/tests/wire/settings/brout.rs`.
- Stack: `cmd/attnd/brout_endpoint_stack_test.go`, `cmd/attnd/home_move_stack_test.go`, `cmd/attnd/attention_supervisor_outpost_stack_test.go`, `cmd/attnd/snooze_stack_test.go`.
- Scenario: `native-agent-queue`.

## Gotchas

- Drive the attention supervisor's models with a fake System One server: apply a document whose custom provider has `protocol = "systemone"` and the fake's `base_url`; `attn brout test` then checks it. `ATTN_TYPESAFE_URL` only sets the `base_url` converted from an older home's `brout.typesafe_key`. Set `brout.listen` to a free loopback port before adding the first routing entry (the default, 7979, can collide with a user-run brout); tests get `127.0.0.1:0` from `ATTN_BROUT_LISTEN` and read the bound address from `brout.state`.
- A mock agent is owed a turn as soon as it finishes booting, in either flow. Expect `owed` before any prompt.
- Typing into an agent does not settle its turn; only a settle, snooze, or auto-settle does. A turn the agent did not open is the user's (`attn turn settle` exits 1 with `only the user settles it`), while the agent can settle a turn it opened with `attn turn open`.
- Every prompt ends in a stop and opens a turn unless the agent is snoozed or it was a notification run with quiet notifications on. Settle between steps that expect `-`.
- `attn turn` acts as the calling session. From a plain shell it prints the queue-off line while attention queue flow is off and is refused once it is on. Drive it through the mock agent.
- From a plain shell, `attn session snooze` and `unsnooze` may act on any live session; from an agent they follow the delegation-chain rule, so a shell's success does not prove agent permissions.
- Auto-settle arms only after user input (`wsctl input` counts; a ring or `attn agent msg` does not). Send the prompt and Enter as two inputs.
- The arm delay is at least 5 seconds and the countdown is at least 3 seconds (`attn settings set` refuses less). The agent must keep working past both; stopping ends the countdown and opens the turn again.
- Typing or moving the pointer pauses the countdown (`SETTLING PAUSED`) until five quiet seconds pass; `wsctl input` counts as typing.
- Pressing ⌘. again after a cancel does not resume the old countdown; it lets the next countdown start after the arm delay.
- On macOS, ⌘. arrives through the File menu, which `bridge key` does not reach; press the real ⌘. too. With no countdown on screen, ⌘. keeps the next turn of the on-screen agent, so a stray press shows `TURN KEPT` later.
- A row's ✓, ☾, ↩, and ••• buttons are not in the tree until the pointer hovers the row; run `bridge hover` on the row before `bridge press` or it times out.
- The mock agent wraps output at the terminal's width; match the start of a line, not its ending.
- ⌘⇧S and the palette's snooze/unsnooze commands exist only in attention queue flow with an agent on screen. "Settle this agent" shows only while the on-screen agent owes a turn the user can settle (either queue in attention queue flow; only the automations queue in desktop flow).
- A ⌘⇧E that jumps instead of settling means the turn had already closed.
- Finished off-screen runs fold under `sidebar.automations.finished` in the attention queue sidebar; runs that owe a turn, are working, or are on screen stay directly under `queue.runs`.
- attn rings an agent 30 seconds after the last `wsctl input` into that terminal. Quiet notifications change nothing while attention queue flow is off.
- Turn ages tick every 30 seconds; a fresh turn reads `now`.
- `queue_show_hidden_sessions` matters only for hidden sessions from shared Codex ([shared-codex.md](shared-codex.md)); the baseline has none.
- Working but wrong: the palette calls attention queue flow "the agent queue", the shortcut sheet labels ⌘↑ and ⌘↓ with the old name for attention queue flow, the row menu says "Unmark priority" where the palette says "Clear priority", and the flow is one setting shared across every profile.
