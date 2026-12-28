# Automations

attn starts a steerable agent on a schedule or an event. An automation is a
prompt with a trigger: by hand, a schedule, or a pull request review request on
GitHub. Each time the trigger fires is an occurrence, and attn starts a run for
it: a full session on the automation's launch desktop that the user can open,
answer and steer like any agent. The automation's continuity setting picks
which session takes the next occurrence: a new session each time, one session
per pull request, or a single session. The user follows runs from a drawer, which leaves a bot's routines to the bot's page ([bots.md](bots.md)).
Runs of an automation whose `join_queue` is off wait, with the agents they
delegate to, in the automations queue, which the user visits with ⌘⇧J.

## Sub-features

- `automation-define`: define an automation in YAML or the app form, with `join_queue` choosing whether its runs and delegates join the attention queue or the automations queue.
- `automation-member`: send a manual or scheduled automation's prompt directly to a crew member's mailbox, ringing them in session or starting a session when between sessions.
- `automation-command`: a manual or scheduled automation that runs shell lines itself, with no session, seed or desktop; one run at a time, with a time limit, an output that can be read while it runs, and a stop.
- `automation-manual`: a `manual` trigger, run from the CLI or the drawer's run button; any other trigger can also be run manually apart from its schedule or review requests.
- `automation-once`: run once at a local date and time (`schedule.at`), then remove the automation in the tick after that time, once no run of it is pending, whether it ran, was skipped or was off; one whose shell command failed stays.
- `automation-revert`: undo the newest change to an automation, a removal included; attn keeps the newest 10 versions.
- `automation-schedule`: run on a cron expression and time zone with `skip` or `latest` catch-up after downtime, showing upcoming run times in the CLI and form.
- `automation-guard`: a scheduled trigger's optional shell command; a run starts only when its trimmed output is nonempty and new.
- `automation-review-request`: a `github_review_requested` trigger that starts one run per pull request in a worktree at the pull request's head.
- `automation-continuity`: reuse a `singleton` or per-PR session across runs (resuming if closed), starting a replacement session on prompt, launch, or location changes while keeping the seed.
- `automation-runs`: each occurrence's run, state (`pending`, `delivered`, `failed`, `cancelled`), and session; a Codex run stays `pending` until its first turn starts and fails with its screen if the agent exits first.
- `next-run`: open the oldest turn owed in the automations queue in either flow, doing nothing when none is owed (settling is in [queue-flow.md](queue-flow.md)).
- `automation-enable`: turn an automation off and on; turning it off cancels runs whose agent has not started, and a schedule turned on again waits for its next time.
- `automation-cleanup`: remove worktrees of finished runs while keeping dirty and active ones, or delete an automation while keeping its seeds, and its runs and versions for 14 days.
- `automation-guidance`: the opening attn sends a run's agent.

## How to get to it

### People

- **Sessions module** (`internal/modules/builtin/sessions/sessions.luau`): runs `automations.toggle` and `session.nextRun` ([modules.md](modules.md)).
- **Keys** (`native/crates/attn-app/src/keymap.rs`): ⌘⇧J (`session.nextRun`) opens the oldest automations queue turn; ⌘⇧E settles an automations queue turn in either flow ([queue-flow.md](queue-flow.md)).
- **Palette** (`native/crates/attn-app/src/palette/commands.rs`): `automations` ("Show automations" / "Hide automations"), `next-run-needing-you` ("Jump to the oldest automation turn"), and "Settle this agent" ([queue-flow.md](queue-flow.md)).
- **Title bar** (`native/crates/attn-app/src/title_bar.rs`): `titlebar.automations` ("Show Automations" / "Hide Automations").
- **Automations drawer** (`native/crates/attn-app/src/automations/drawer.rs`): "New automation", "Close automations", per-automation rows with enable switch, "Run now" (prompts inline for a pull request URL on worktree automations), "Edit", failure badge, "Trust folder in Codex" / "Trust folder in Claude", a shell command's lines, last change, "Stop", "Run again" and last lines, guard outcome/history/error, and clickable run rows that open or resume the run's session, or show what a command printed.
- **Automation form** (`native/crates/attn-app/src/automations/form/view.rs`): name, Runs (`automations.form.runs`: Agent, or Shell command with `automations.form.command` and `automations.form.time-limit`), folder with Browse, trigger (manual, scheduled, or GitHub review request), schedule composer (`native/crates/attn-app/src/automations/schedule.rs`: Every, On days, Monthly, Once, Cron, cron field, Once's date and time, next runs/checks preview, time zone, optional "Only run if" guard), repositories, harness, model, Advisor (`automations.form.advisor-trigger`), prompt, Advanced section (`automations.form.join-queue` "Runs join the queue", continuity, catch-up, manual location, local clones, executable, Show definition with Copy), Save, Cancel, and Delete / Confirm delete.
- **Sidebar and attention queue bar**:
  - Runs are agent tiles on their launch desktop, marked ⚡.
  - Desktop flow (`native/crates/attn-app/src/sidebar/mod.rs`): automations queue agents on unslotted automation-only desktops collect under `sidebar.automations.section` (finished rows folded under `sidebar.automations.finished`, waiting chip `sidebar.automations.needing`, drawer button `sidebar.automations.all`; collapsed rail chip `rail.automations`). Runs on numbered or shared desktops, or with `join_queue` on, stay under their desktop.
  - Attention queue flow (`native/crates/attn-app/src/sidebar/queue_view.rs`): flat Automations section `queue.runs` with active `queue-run.<session>` rows (hover ✓ to settle), finished off-screen runs under `sidebar.automations.finished`, waiting pill `queue.runs.needing`, drawer button `queue.runs.all`, and attention queue bar chip `queue-bar.runs`.
- **Their own shell**: `attn automation`, below.

### Agents

- `attn automation` (`internal/catalog/content/automation.yaml`) and MCP tools `automation_<verb>`: `validate --file`, `apply --file` (`--launch-desktop`, `--desktop-name`), `list`, `show <id>` (YAML unless `--json`), `run <id>` (`--input-file`, `--pr-url`, `--request-id`), `runs <id>`, `output <id>` (`--run`), `stop <id>`, `enable <id>`, `disable <id>`, `delete <id>`, `revert <id>`, `cleanup <id>`, and `set <id>` (`--launch-desktop`, repeatable `--path <field>=<path>` for `location.path`, `repository_sources.default.path`, `repository_sources.overrides.<repository>.path`, `launch.executable`; see [outposts.md](outposts.md)), all taking `--profile`. `automation_run` returns once recorded (`pending`) while `automation_runs` tracks delivery; the CLI waits until the session launches. Launch desktops are in [desktops.md](desktops.md).
- Prompts: a run's opening combines delegation identity, automation prompt, seed and checks, optional self-close guidance when `join_queue` is false, and PR untrusted-data rules (`internal/prompts/content/delegation/identity.md`, `seed.md`, `seed-checks.md` and `seed-no-checks.md` in `internal/prompts/content/agents/delegation/`, `internal/prompts/content/automation/target.md`, `data.md`, `local-review.md`, `close-when-done.md`, `close-when-done-tools.md`, `end-turn.md`, the session start cause `internal/prompts/content/session/start-cause-automation.md`, a member's run `automation/member-message.md`); later occurrences ringing a kept session include the matching `join_queue` and `attn turn open` instructions (`occurrence-note.md`, `in-queue.md`, `open-turn.md`, `open-turn-tools.md`).

### Triggers

- A schedule comes due: the scheduler checks every minute, running `trigger.guard` first when set and launching only on nonempty, changed output (`rust/attnd/crew/src/automations_schedule.rs`).
- A GitHub pull request review request arrives on refresh, starting a run; a changed head or withdrawn request settles it (`rust/attnd/crew/src/automations_github.rs`).
- Hourly retention prunes settled runs past `ATTN_AUTOMATION_RETENTION_KEEP` and `ATTN_AUTOMATION_RETENTION_MIN_AGE` along with clean worktrees and occurrence files, keeping dirty worktrees and live or continuing sessions, and deletes a removed automation with its runs and versions once its removal and its newest run are older than the minimum age (`rust/attnd/crew/src/automation_retention.rs`; `ATTN_AUTOMATION_RETENTION_SWEEP_INTERVAL` shortens the interval).
- Run outcomes and ready work emit seed updates for watchers of the run's seed ([garden.md](garden.md), [inbox.md](inbox.md)).

## Driving it

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says. On Linux, run every command that reaches the app inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'`, and use the Linux chords: `mod+alt+k` for the command palette and `mod+alt+j` for the oldest automation turn.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-automations.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Make a run folder with `R=$(mktemp -d /tmp/drive-attn-automation-run.XXXX) && echo "export R=$R" >> $DRIVE_ENV`, and save this fixture as `$R/.attn-mock-agent.json`:

```json
{"version": 1, "resumable": true, "turns": [
  {"includes": "Drive automation", "actions": [
    {"type": "reply", "text": "Which change should I review next?"}]}
]}
```

- Make an agent folder with `A=$(mktemp -d /tmp/drive-attn-automation-agent.XXXX) && echo "export A=$A" >> $DRIVE_ENV`, and save this fixture as `$A/.attn-mock-agent.json`:

```json
{"version": 1, "turns": [
  {"includes": "run-automation", "actions": [
    {"type": "capture", "name": "id", "pattern": "run-automation (\\d+)"},
    {"type": "attn", "args": ["automation", "run", "{{id}}"]}]}
]}
```

- Trust the run folder in Codex. A Codex run in a folder outside the projects folder and the Notebook that no agent has worked in fails with `<dir> is outside the projects folder and the Notebook, no agent has worked in it ... and Codex does not trust it`. Start a session there and send it one prompt, so a conversation starts: `wsctl add-session --cwd $R --agent codex --label trust-run --id trust-run --place`, find its terminal in `wsctl list`, and run `wsctl input --id <terminal> --text "hello" --enter`. The prompt has to be typed: Codex trusts a folder only after a conversation starts in it. The drawer's "Trust folder in Codex" button on a failed run opens such a session and leaves the typing to you. Wait until `./attn agent peek trust-run` no longer shows `working`.
- Write a manual definition with the folder's paths filled in. Leave out `launch.executable`: the daemon refuses it for `driver: codex`, because every Codex session runs on its profile's shared app server, and the instance's env already routes Codex to the mock agent.

```bash
cat > $P/manual.yaml <<EOF
api_version: attn.dev/automations/v1alpha1
name: Drive automation
trigger:
  type: manual
prompt: |
  Drive automation: ask which change to review next.
launch:
  driver: codex
  model: mock-agent-1
location:
  type: directory
  path: $R
EOF
```

`<id>` is the number `apply` prints as `id`. `<run>` and `<session>` come from `./attn automation runs <id>`. Wherever a step waits for a run, re-read until the run shows, and fail the check if a deadline passes first.

- **Validate and apply.** Run `./attn automation validate --file $P/manual.yaml`: it prints `{"valid": true}`. Run `./attn automation apply --file $P/manual.yaml --launch-desktop own --desktop-name "Drive automations"`: it prints the definition as JSON with its `id`, `"enabled": true` and `"trigger_type": "manual"`. `./attn automation list` includes it, and `./attn automation show <id>` prints `# Profile: <name>`, `# Launch desktop: Drive automations` and the YAML.
- **Run from the shell.** Run `./attn automation run <id>`. It prints the run as JSON. Re-read `./attn automation runs <id>` until the run shows `"state": "delivered"` and a `session_id`. Then `./attn agent peek <session>` shows `Which change should I review next?` and `turn: owed to this session`, and `wsctl list` shows the run's tile on a desktop named `Drive automations`.
- **Retry and structured input.** Write `{"topic": "drive"}` to `$P/input.json`. Run `./attn automation run <id> --request-id drive-1 --input-file $P/input.json` twice: both print the same run `id`, and `./attn automation runs <id>` lists it once. A run with a new request id adds a run.
- **An agent runs it.** Run `wsctl add-session --cwd $A --agent claude --label auto-agent --id auto-agent --place`, find its terminal in `wsctl list`, and run `wsctl input --id <terminal> --text "run-automation <id>" --enter`. `./attn agent peek auto-agent` shows the run as JSON, and `./attn automation runs <id>` lists one run more than before.
- **Open and close the drawer.** Press `titlebar.automations`, named "Show Automations": `bridge wait '{"target":{"key":"automations"}}'` answers, and `bridge state '{"of":"automations"}'` shows `present: true` and a definition named `Drive automation`. `automations.close` and Escape close it. The palette's "Show automations" opens it again.
- **Run from the drawer.** Press `automations.select.<id>`, then `automations.run-now.<id>`: `automations.runs` lists the new run as `automations.run.<run>`, and `./attn automation runs <id>` agrees. Pressing `automations.run-open.<run>` opens the run's session. When that session has closed, the press sends the ledger's `session_reopen` first and opens the session once the daemon answers. A worktree automation first shows `automations.pr.<id>` for a pull request URL; `automations.pr-run` with the field empty shows `automations.pr-error.<id>`.
- **The automations queue.** Add `join_queue: false` to `$P/manual.yaml` and apply it again with its `id`: `wsctl list` shows `"automations_queue": true` on each of its live runs. Get two of its runs owed a turn. Press `mod+j`: it never opens a run. Press `mod+shift+j` (`mod+alt+j` on Linux) with `bridge key`: `bridge state '{"of":"window"}'` shows the oldest owed run on screen. The palette's "Jump to the oldest automation turn" does the same. Once nothing is owed in the automations queue, `mod+shift+j` does nothing.
- **A delegate joins its run's queue.** Save `{"includes": "zz-delegate-now", "actions": [{"type": "attn", "args": ["delegate", "--brief", "Check the flaky test", "--cwd", "<run folder>", "--agent", "claude", "--model", "default", "--name", "flake-check"]}]}` as a turn in `$R/.attn-mock-agent.json`, with `$R` written out, and run `wsctl input --id <session> --text "zz-delegate-now" --enter` on a run: `wsctl list` shows `flake-check` with the run as its `dispatcher_session_id` and `"automations_queue": true`, and it sits under the Automations section.
- **Settle through the automations queue.** Turn queue flow on ([queue-flow.md](queue-flow.md)) and get two of the runs owed a turn. Press `mod+shift+j`, then `mod+shift+e`: the other run comes on screen. Press `mod+shift+e` again: the queue's oldest turn comes on screen, or home shows with "Take me to the next agent that needs you" checked when the queue owes nothing.
- **The automations queue in the sidebar.** In queue flow, the queue sidebar lists `queue.runs` with `queue.runs.needing` while runs need the user, `queue.runs.all` to open the drawer, active `queue-run.<session>` rows directly underneath (which settle with `.settle`), and finished off-screen runs folded under `sidebar.automations.finished`. Collapse the sidebar: `queue-bar.runs` counts the runs and those needing the user, hovering it shows `queue-bar.runs-peek`, and pressing it opens the oldest owed turn.
- **Move the runs to the queue.** Set `join_queue` back to `true` in `$P/manual.yaml` and apply it again, or press `automations.edit.<id>`, press `automations.form.advanced`, switch `automations.form.join-queue` on and press `automations.form.save`. The runs and their delegates lose `automations_queue` and join the queue's rows.
- **Turn it off and on.** Run `./attn automation disable <id>`: the definition prints with `"enabled": false`, and `./attn automation run <id>` exits 1 with `automation <id> is disabled`. In the drawer, press the switch `automations.toggle.<id>`: `bridge state '{"of":"automations"}'` shows `enabled: true`, and so does `./attn automation list`. Press it again for `enabled: false`, then run `./attn automation enable <id>`: the definition prints with `"enabled": true`, and the drawer shows the automation on again. A refusal shows `automations.toggle-error.<id>`.
- **Edit in the form.** Press `automations.edit.<id>`: `automations.form` replaces the list and the state's `form.status` is `ready`. Press `automations.form.name`, select all with `mod+a`, type `Drive automation edited` and press `automations.form.save`: `./attn automation show <id>` prints the new name with the same `launch`. The Desktop select under "Runs as" is `automations.form.<id>.desktop` (`automations.form.new.desktop` on a new automation); choose a desktop or "A new desktop…", name it in `launch-desktop.name`, and save: `./attn automation show <id>` prints that `# Launch desktop:`.
- **Create a schedule with a guard.** Write `exit 0` to `$R/guard.sh`. Press `automations.new`, then `automations.form.trigger-scheduled`. The schedule composer's tabs are a segmented control under `automations.form.schedule-tabs`; the cron field is `automations.form.cron`, the time zone `automations.form.time-zone`, and `automations.form.next-runs` lists the daemon's preview. Typing part of a zone, such as `stockh`, lists the matching zones under the field as `automations.form.time-zones-option-<zone>`. Press one, or walk them with Down and Up and press Enter, and the zone fills the field and the preview follows it. Escape hides them. Type `* * * * *` into the cron field and `sh guard.sh` into `automations.form.guard`: the next runs read as next checks. Fill name, folder and prompt and save. Reopen it: the guard is there. Clear it and save to remove it. A field's rule shows under it as `<field>.error` once the keyboard leaves it.
- **Run once.** Press `automations.new`, then `automations.form.trigger-scheduled`, and press the `Once` segment of `automations.form.schedule-tabs` by its place, because its key is not unique in the form. The cron field goes away. `automations.form.schedule-once-date` holds tomorrow's date, and `automations.form.schedule-once-hour-trigger` and `automations.form.schedule-once-minute-trigger` open the time's selects. Set a time two minutes ahead: `automations.form.next-runs` shows that one time. A time that has passed shows `automations.form.schedule.error` and holds Save. Fill the harness, name, folder and prompt and save. The row's trigger reads `Once — ` with the date, time and zone. Reopen it: `Once` is chosen with the same date and time. Within a minute after its time, `./attn automation list` and the drawer no longer show it, and `./attn automation runs <once-id>` lists its one run.
- **Run a shell command.** Save a definition with `trigger: {type: scheduled, schedule: {cron: "* * * * *", time_zone: UTC}, catch_up: latest}`, `command: {run: "echo begun; sleep 20; echo done"}` and `location: {type: directory, path: $R}`, and apply it. Within two minutes `./attn automation runs <id>` lists a run whose `command` has `"running": true`, while `./attn automation output <id>` prints `begun`, `./attn automation run <id>` is refused with `only one runs at a time`, and `wsctl list` shows no new session. In the drawer, `automations.command.<id>` shows the lines, `automations.stop.<id>` replaces "Run now", and `automations.run-open.<run>` shows the output growing as `automations.run-output.<run>`. After its end the run is `delivered` with `"exit_code": 0`. Press `automations.stop.<id>` during another run: it is `cancelled`, and the output ends with `[attn: stopped on request]`. In the form, change the command to `echo oops; exit 3` and save: the next run shows `automations.failure.<id>`, `automations.last-lines.<id>` with `oops`, and "Run again". Delete the automation afterwards.
- **Undo a change.** Change `$P/manual.yaml`'s prompt and apply it with its `id`. `./attn automation revert <id>` prints `"removed": false` with the definition, and `show` prints the earlier prompt; a second revert brings the change back. After `./attn automation delete <id>`, a revert puts it back in `list`. Reverting an automation just made prints `"removed": true`. Reverting to a one-time schedule whose time has passed exits 1 with `has passed` and the time now.
- **Move the launch desktop.** Run `./attn automation set <id> --launch-desktop 8`. It prints the launch desktop item as JSON, and `./attn automation show <id>` prints a `# Launch desktop:` line that no longer reads `Drive automations`.
- **A schedule.** Write the definition and apply it:

```bash
cat > $P/scheduled.yaml <<EOF
api_version: attn.dev/automations/v1alpha1
name: Drive schedule
trigger:
  type: scheduled
  schedule:
    cron: "* * * * *"
    time_zone: UTC
  continuity: singleton
  catch_up: skip
prompt: |
  Drive automation: report the time.
launch:
  driver: codex
  model: mock-agent-1
location:
  type: directory
  path: $R
EOF
./attn automation apply --file $P/scheduled.yaml
```

  `<schedule-id>` is the `id` that `apply` prints. The scheduler runs every minute, so re-read `./attn automation runs <schedule-id>` for up to two minutes until it lists a `delivered` run. Then re-read for up to two more minutes until a second run appears with the same `session_id`. `bridge state '{"of":"automations"}'` shows the definition with `canRunNow: true`. Disable it when done.
- **Edit a singleton with previous sessions.**
  - On an enabled schedule, rename it and change the guard or catch-up setting, keeping the same `id`. The schedule's next run keeps the session.
  - Have that agent harvest its seed. The next occurrence replants the seed and reuses the session.
  - Change the prompt and apply again. `./attn automation show <schedule-id>` labels the last run's session as superseded until the next occurrence starts its replacement. `runs <schedule-id>` keeps all occurrences and marks the old session's `automation.superseded` as `true`. The drawer's run history labels that session "Superseded session" and still opens it.
  - In queue flow the Automations section and queue bar count only the current session, including when the old sessions are recoverable. An old session that is still owed a turn remains reachable through the next-run pill, palette and ⌘⇧J.
  - Editing the prompt does not stop the old session's agent.
  - Repeat the prompt edit to check that two previous sessions still leave one current run, then disable the schedule.
- **Change a singleton's harness or prompt.**
  - Set `ATTN_AUTOMATION_SCHEDULE_INTERVAL=1s` in the instance shell before the daemon starts. Then apply `scheduled.yaml` with `schedule: {cron: "@every 3s", time_zone: UTC}`.
  - When a run is `delivered`, disable the schedule and note its `seed_id` and `session_id`.
  - Change `driver: codex` to `driver: claude`. Apply the file with the same `id`, and enable the automation again. The next `delivered` run in `./attn automation runs <schedule-id>` has a new `session_id` and the same `seed_id`, and the old run reads `automation.superseded: true`. `./attn seed show <seed>` names the new session as tender. The seed's move note records that the new session forced `attn seed tend` while the old session held the seed. `wsctl list` still lists the old Codex session.
  - Change the prompt and apply again: the next run has a new `session_id` and the same `seed_id` again.
  - Disable the schedule when done.
- **Close a singleton's session.** On the enabled schedule, after a second run reuses the first run's session, disable it and close that session from its tile or with `wsctl rm-session --id <session>`. `./attn automation show <schedule-id>` still shows the session as current. Enable it again: the next occurrence reopens the same session on its conversation and seed. Disable it when done.
- **A guarded schedule.** Before starting the daemon, set `ATTN_AUTOMATION_SCHEDULE_INTERVAL=1s` in the instance shell. Use `scheduled.yaml` with `schedule: {cron: "@every 3s", time_zone: UTC}`, `continuity: singleton` and `guard: cat state.txt`. Write `red` to `$R/state.txt`, validate and apply the definition, and capture `./attn automation show <guard-id>`, `list` and `runs <guard-id>` at each step. Wait on an `automations_changed` broadcast, then read `list` for the expected `guard_check`.
  - Wait for the first check, then read `list`. The check reads `launched`. The run's opening names an occurrence input file containing `"guard_output":"red"`. Read the file from the run's agent to prove the input arrived.
  - Wait for the next check, then read `list`. The check reads `unchanged`, `checks_since_run` increases, and no run is added.
  - Empty `state.txt`. The next check reads `empty` and adds no run. Write `red` again. The next check launches again on the same singleton session.
  - Write `blue`. The next check launches with `guard_output` of `blue`.
  - Change the guard to `echo broken >&2; exit 17` and apply it with the same `id`. The next check reads `failed` with `exit 17: broken` and adds no run.
  - Change the guard to `sleep 120`. After that check, `show` reads `guard timed out after 60s`, and `list` agrees. Disable the automation when done.
- **Read the guard in the drawer.** Open the drawer with `titlebar.automations` or the palette. After each check, `automations.guard.<guard-id>` reads `Guard: ` with `launched`, `unchanged`, `empty` or `failed`, when it was checked, and its count of checks since the last run. A failed check also shows `automations.failure.<guard-id>`, named "Failed", and its reason in `automations.guard-error.<guard-id>`.
- **A review request.** Make a local repository that the mock GitHub's `owner/repo` points at, holding the fixture so the review run's agent has something to say:

```bash
G=$(mktemp -d /tmp/drive-attn-review.XXXX)
echo "export G=$G" >> $DRIVE_ENV
git -C $G init -q
git -C $G remote add origin https://mock.github.local/owner/repo.git
cp $R/.attn-mock-agent.json $G/
echo fixture > $G/README.md
git -C $G add README.md .attn-mock-agent.json
git -C $G -c user.name=drive -c user.email=drive@example.invalid commit -q -m fixture
curl -s -X POST "$ATTN_MOCK_GH_URL/__control/head" -H 'content-type: application/json' -d "{\"sha\":\"$(git -C $G rev-parse HEAD)\"}"
cat > $P/review.yaml <<EOF
api_version: attn.dev/automations/v1alpha1
name: Drive review
trigger:
  type: github_review_requested
  repositories:
    mode: all_accessible
    include: [mock.github.local/owner/repo]
prompt: |
  Drive automation: review the pull request.
launch:
  driver: codex
  model: mock-agent-1
location:
  type: repository_worktree
  repository_sources:
    default: {type: managed_cache}
    overrides:
      mock.github.local/owner/repo:
        type: local_clone
        path: $G
EOF
./attn automation apply --file $P/review.yaml
```

  `<review-id>` is the `id` that `apply` prints. A repository-worktree run needs the same trust as the run folder: start a Codex session in `$G` and send it one prompt, as the preconditions do for `$R` (`--cwd $G --label trust-review --id trust-review`). Run `wsctl refresh-prs`. It prints `PR refresh completed` and establishes the automation's initial observation. Existing review requests do not start runs. Withdraw the mock request with `curl -s -X POST "$ATTN_MOCK_GH_URL/__control/requested" -H 'content-type: application/json' -d '{"active":false}'`, then run `wsctl refresh-prs`. Request review again with the same `curl` command carrying `'{"active":true}'`, then run `wsctl refresh-prs`. Re-read `./attn automation runs <review-id>` for up to 45 seconds until a run is `delivered`. `./attn agent list --json` gives the run's session's `directory`, and `git -C <directory> rev-parse HEAD` equals `git -C $G rev-parse HEAD`.
- **A Codex run that exits before its first turn.**
  - Write a stand-in Codex that leaves a screen and exits, `printf '#!/bin/sh\necho "thread/start failed during TUI bootstrap: drive refusal"\nexit 1\n' > $P/codex-exits && chmod +x $P/codex-exits`, and apply `manual.yaml` again with `name: Drive failing launch` and `executable: $P/codex-exits`.
  - Run `./attn automation run <failing-id>`. If Codex has already exited, the command exits 1 and names `codex exited with code 1 before its first turn` and the screen. Otherwise the command prints the run `pending`.
  - Re-read `./attn automation runs <failing-id>` until the run is `failed` with that `last_error`. The run is never `delivered`, and `./attn seed show <seed>` shows the run's seed withered with a note carrying the screen. The drawer marks the automation with its failure badge.
  - Delete the automation when done.
- **Run one pull request by hand.** A manual automation with a repository location takes a pull request URL. Write `$P/pull-request.yaml` like `review.yaml`, with `name: Drive pull request` and `trigger: {type: manual}` in place of the review trigger. Apply it, then run `./attn automation run <pull-request-id> --pr-url https://mock.github.local/owner/repo/pull/42`. It prints the run as JSON, and `./attn automation runs <pull-request-id>` shows it `delivered`.
- **Clean up and delete.** Run `./attn automation cleanup <id>`: it prints `cleaned`, `kept_dirty` and `kept_active` lists. Press `automations.edit.<id>`, then `automations.form.delete`: it reads "Confirm delete". Press it again: `./attn automation list` no longer lists `<id>`. Pressing anything else first disarms it. Run `./attn automation delete <schedule-id>`: it prints `{"deleted": <schedule-id>}`. Do the same for `<review-id>` and `<pull-request-id>`.
- **Start a scheduled or review automation by hand.** Run `./attn automation run <schedule-id>` on a guarded singleton: the run is `delivered` with a `manual:` `occurrence_key` and its own session, the guard's command has not run, and `./attn automation show <schedule-id>` says nothing about a superseded session. Run `./attn automation run <review-id>`: it exits 1 naming `--pr-url`. With `--pr-url https://mock.github.local/owner/repo/pull/42` the run is `delivered`.
- **A run that closes itself.** Apply a definition with `join_queue: false`, `continuity: singleton` and `schedule: {cron: "@every 25s", time_zone: UTC}` in a run folder whose fixture's first turn matches `close yourself if the result needs nothing from the user`, captures `seed \`(s-[a-z0-9]+)\``, and runs `seed harvest {{seed}} -m …` then `agent close --self -m …` as `attn` actions, with `"resumable": true`. Set `ATTN_AUTOMATION_SCHEDULE_INTERVAL=1s` before the daemon starts. After the first run, `./attn session show <session>` reads `closed … by itself` with the reason, `./attn automation runs <id>` reads `delivered` and the seed is harvested. The next occurrence replants and tends the same seed and reopens the same session on its conversation. Pressing the closed run's `automations.run-open.<run>` in the drawer reopens its session on its conversation and opens it, as `./attn session reopen <session>` and the ledger's Reopen do.
- **Message a crew member.** Run `./attn crew create Wren --agent claude` and `./attn crew set Wren --cwd $C`. Write `$P/member.yaml` with `name: Drive member`, `trigger: {type: manual}`, `member: Wren` and a `prompt`, and no `launch` or `location`. `./attn automation validate` prints `{"valid": true}`, `apply` prints the definition with `"member": {"name": "Wren", "ref": "member:wren"}`, and `./attn automation show <member-id>` prints `# Messages: Wren (member:wren)` and `member: member:wren` in the YAML. After `./attn crew rename Wren Ivy`, applying that YAML again keeps `"ref": "member:wren"` and names Ivy. With Wren between sessions, `./attn automation run <member-id>` prints the run `delivered` with `member` and no `seed_id` or `session_id`. Re-read `./attn crew list --json` until Wren has a `binding_session`: `./attn agent peek <session>` shows the inbox doorbell, and `./attn agent inbox --session <session>` prints `🔔 The automation "Drive member", which the user set up, ran and sent you this message:`, the prompt, and the path of the run's occurrence file as untrusted data. Run it again with Wren in session: Wren's session stays the same and the inbox prints the next message. File Wren's letter with `./attn handoff -m "…" --session <session>` and run it again: a new session starts for the message. A snoozed session gets it the same way. After `./attn crew retire Wren`, `run` exits 1 with `Wren is retired, so the message was not delivered`, `runs` lists that run `failed`, and `validate` exits 1 with `member: Wren is retired`. For a schedule, set `ATTN_AUTOMATION_SCHEDULE_INTERVAL=1s` before the daemon starts and apply `schedule: {cron: "@every 3s", time_zone: UTC}` with `catch_up: skip`: each occurrence is a `delivered` run naming Wren.
- **Proof.** In `$P`, keep each `./attn` command's output and exit code, `./attn automation runs <id>` after each run, `./attn agent peek <session>`, `bridge state '{"of":"automations"}'` after each drawer and form action, `bridge state '{"of":"desktops"}'` after each next-run press, and `bridge tree` with the drawer and the form open. Capture `bridge shot '{"path":"<P>/automations-drawer.png"}'` and `<P>/automations-form.png`, where `<P>` is the folder's path written out. Name each file for its way in, such as `automations-drawer-run-now-state.json`.

## Contexts

- **Durability across restarts**: definitions, occurrences, and runs survive daemon restarts, and runs' sessions come back like any session. After downtime, `catch_up: latest` runs the latest missed occurrence while `skip` waits for the next.
- **Linux**: `attn automation` works the same on Linux; `session.nextRun` is Ctrl+Alt+J.
- **Outposts**: automations have no host field; runs start on the home machine.
- **Profiles**: each automation, its runs, seeds, and launch desktop stay inside the profile that applied it; outside attn, `--profile` picks the profile on every verb.
- **Performance and idle cost**: the scheduler ticks once a minute whether or not anything is due, and finished runs' worktrees stay on disk until retention or `attn automation cleanup` removes them.
- **Harnesses**: `launch.driver` accepts `claude` or `codex` (with `model`, `effort`, `executable`, and for Claude only `advisor`); plugin harnesses are refused, and the form offers Claude and Codex. Runs receive the same opening across harnesses.
- **Keyboard and native input**: ⌘⇧J and the palette reach automations queue turns; the drawer and form are pointer-first with standard Tab and Enter navigation.
- **Compatibility across versions**: definitions with `enabled` are refused (`use 'attn automation enable' or 'attn automation disable'`), definitions with `policy` are refused (`scheduled triggers take continuity and catch_up directly`), and unknown fields are refused by name.
- **Flow**: in both flows, the automations queue holds runs of automations with `join_queue: false` and all their delegates, while other runs join the attention queue. In attention queue flow, the attention queue sidebar shows `queue.runs` (finished off-screen rows under `sidebar.automations.finished`) and the attention queue bar counts runs and owed turns; superseded singleton sessions stay in run history and remain reachable by ⌘⇧J while owed. In desktop flow, automations queue agents on unslotted automation-only desktops collect under `sidebar.automations.section` (collapsed rail `rail.automations`), while those on numbered or shared desktops stay under their desktop marked ⚡, and settling never moves the user.
- **Accessibility**: each row's blank stretch is clickable but hidden from VoiceOver, which reaches the row via `automations.select.<id>`. The time zone field names the highlighted zone as its active descendant, and the suggestion popup body is not a control.

## Tests

- Wire: `native/crates/attn-app/tests/wire/automations.rs`, `native/crates/attn-app/tests/wire/automations/form.rs`, `native/crates/attn-app/tests/wire/automations/runs.rs`, `native/crates/attn-app/tests/wire/sidebar_automation.rs`, `internal/daemon/automation_*_wire_test.go`, `internal/daemon/automations_queue_wire_test.go`, `internal/daemon/automation_wire_test.go`, `internal/daemon/garden_profile_automations_wire_test.go`.
- Stack: `internal/daemon/automation_codex_launch_stack_test.go`.

## Gotchas

- A run that messages a crew member reads `delivered` once the message reaches the mailbox, before any session reads it (verify via the member's inbox); `member.session_id` names the member's current session, not necessarily the one that read the message.
- A mail-started session needs the shared PTY host (`make build-pty-host` before `write-env.sh` per [../SKILL.md](../SKILL.md)), or starting the member fails with `the shared terminal host is unavailable` while the run still reads `delivered`.
- `location.path` must be an existing absolute folder (`~` and relative paths are refused).
- The run's agent reads its fixture from `location.path`; for a review request that is the worktree, so commit `.attn-mock-agent.json` in the test repository or the delivered run stays silent.
- A run needs the user only while it owes a turn (stopped and unsnoozed); ⌘⇧J skips working and snoozed runs.
- Schedules fire on the minute tick; set `ATTN_AUTOMATION_SCHEDULE_INTERVAL` before starting the daemon to shorten it, and allow up to two minutes per occurrence on the default tick.
- A review run fires on the next pull request refresh (`wsctl refresh-prs`), not immediately when the mock GitHub changes; the mock lists `owner/repo#42` only after `/__control/head` sets a commit.
- The first GitHub observation after applying or enabling records existing review requests without starting runs; trigger a fresh request afterward.
- Disabling an automation cancels runs whose agent has not started; already-started runs stay `pending` until their first turn or exit, and delivered runs keep their sessions.
- Codex and Claude runs require a folder attn knows the user trusts (`docs/guide/reference/sessions.md`, "Does an agent ask me to trust its folder?"), or one the harness's own config already trusts; otherwise the run fails before launch. The instance's `projects_directory` defaults to your real `~/projects`, so put the run folder elsewhere to drive the refusal.
- A Codex run sitting on a modal or bootstrap screen stays `pending` across daemon restarts until its first turn starts or it exits.
- Mock conversations are resumable only with `"resumable": true` in the fixture; otherwise closing a singleton leaves nothing to resume and the next occurrence starts a fresh session and seed.
- Closing a session keeps attn's copy of its conversation, so deleting a mock transcript after a close does not make a singleton unresumable; use `wsctl kill-session` before deleting the transcript to test the unresumable path.
- Guards run via `/bin/sh -c` with the login-shell environment; a pipeline reports the last command's exit status, so capture upstream commands first (e.g. `refs=$(...) && ...`) so an upstream failure reads `failed` instead of `empty`.
- Guards fail after 60 s or more than 65,536 stdout bytes (failure detail keeps the last 2,048 stderr bytes).
- Empty guard output clears the handled output while a failed check keeps it; after a failed/cancelled run or guard command edit, identical output launches again, and disable/enable preserves the latest check.
- Skipped guard checks create no run; `checks_since_run` resets when a new run is claimed.
- Manual "Run now" / `attn automation run` skips guards, starts its own session, and leaves the schedule cursor, singleton, and guard state untouched. Worktree automations require `--pr-url`, and non-worktree automations refuse `--pr-url` with `a pull request runs only an automation whose location is repository_worktree`.
- Working but wrong: a run reads `delivered` once its first turn starts (Codex) or its session starts (other harnesses), regardless of what the agent does next; prove a run by its agent's screen, not only by its state.
