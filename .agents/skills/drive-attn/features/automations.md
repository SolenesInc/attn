# Automations

attn starts a steerable agent on a schedule or an event. An automation is a
prompt with a trigger: by hand, a schedule, or a pull request review request on
GitHub. Each time the trigger fires is an occurrence, and attn starts a run for
it: a full session on the automation's launch desktop that the user can open,
answer and steer like any agent. The automation's continuity setting picks
which session takes the next occurrence: a new session each time, one session
per pull request, or a single session. The user follows runs from a drawer.
Runs of an automation whose `join_queue` is off wait, with the agents they
delegate to, in the automations queue, which the user visits with ⌘⇧J.

## Sub-features

- `automation-define`: a definition in YAML (`attn.dev/automations/v1alpha1`), validated, applied and shown again. The app's form does the same. `join_queue`, true when left out and refused with `member`, picks the queue its runs and their delegates join; each session carries `automations_queue` when its dispatch root is a run of an automation whose `join_queue` is false (`wsctl list`).
- `automation-member`: a definition with `member` in place of `launch` and `location`, on a manual or scheduled trigger. Each run puts one `automation` item in the member's mailbox, which rings the member in session or starts a session for a member between sessions. The run has no seed or session, and summaries carry `member`. The app's form does not offer it yet.
- `automation-manual`: a `manual` trigger, run from the CLI or the drawer's run button. Any other trigger runs the same way, apart from its schedule or review requests.
- `automation-schedule`: a `scheduled` trigger with a cron and a time zone, and `catch_up` of `skip` or `latest` after downtime. `attn automation list` gives an enabled schedule's `next_run_at`, and `automation_schedule_preview` over `wsctl request` gives the next five times for a cron and time zone, or an error.
- `automation-guard`: a scheduled trigger's optional shell command. A run starts when its trimmed output is nonempty and new.
- `automation-review-request`: a `github_review_requested` trigger that starts a run in a worktree at the pull request's head, one per pull request.
- `automation-continuity`: `fresh` or `singleton` for schedules. Review requests always get one session per subject. A singleton automation reuses its session after you edit its name, schedule, guard or catch-up, and replants its seed after the seed is harvested or withered. If you change the prompt, the launch contract (harness, model, effort or advisor) or the location, the next occurrence starts a replacement session, and the replacement takes over the old session's seed. The seed's log records the forced move. If the old session watches the seed, attn tells it about the move. The old session keeps running. The replacement keeps taking the seed until one of its runs is delivered. After that, if the old session tends the seed again, later occurrences fail and name the old session as the seed's tender instead of taking the seed back. A pull request's reviewer follows the same rules. Closing the session of a singleton or of a pull request's reviewer keeps that session, and the next occurrence reopens it on its conversation. If the session has stopped and attn cannot resume its conversation, the next occurrence starts a fresh session and seed.
- `automation-runs`: each occurrence's run, the run's state (`pending`, `delivered`, `failed`, `cancelled`) and its session. A run that starts a Codex session stays `pending` until that agent starts its first turn. A run that starts a Sigma session, or another harness on a server link, stays `pending` until its server first reports the conversation. If the agent exits first, the run fails with the screen it left.
- `next-run`: open the oldest turn the automations queue owes, in either flow, and do nothing when none is owed. `run-settle` in [queue-flow.md](queue-flow.md) covers settling it.
- `automation-enable`: turn an automation off and on. Turning it off cancels its runs whose agent has not started.
- `automation-cleanup`: remove the worktrees of finished runs, keeping dirty and active ones. Delete an automation, keeping its seeds and run history.
- `automation-guidance`: the opening attn sends a run's agent.

## How to get to it

### People

- ⌘⇧J (`session.nextRun`, `native/crates/attn-app/src/keymap.rs`) opens the oldest turn the automations queue owes.
- Palette (`native/crates/attn-app/src/palette/commands.rs`): `automations` ("Show automations" or "Hide automations"), and `next-run-needing-you` ("Jump to the oldest automation turn").
- Title bar: the automations button `titlebar.automations`, labelled "Show Automations" or "Hide Automations" (`native/crates/attn-app/src/title_bar.rs`).
- The automations drawer (`native/crates/attn-app/src/automations/drawer.rs`): "New automation", "Close automations", and per automation its row, the on and off switch, "Run now" (an automation with a pull request worktree asks for a pull request URL inline first), "Edit", a failure badge, "Trust folder in Codex" or "Trust folder in Claude" when the latest run failed because that harness does not trust the folder, and its runs, each of which opens its session. A guarded automation shows its latest guard outcome, when it was checked, and the checks since the last run. A failed guard shows the Failed badge and its reason.
- The form (`native/crates/attn-app/src/automations/form/view.rs`): name, folder, trigger (manual, scheduled or GitHub review request), the schedule composer (`native/crates/attn-app/src/automations/schedule.rs`: tabs Every, On days, Monthly and Cron, the cron field, the next runs from `automation_schedule_preview`, and the time zone), an optional "Only run if" command for schedules, Browse on the folder, repositories, harness and model, an Advisor select (`automations.form.advisor-trigger`, Off or one of the harness's models) for a harness whose catalog entry says it takes an advisor, prompt, one Advanced section (the switch `automations.form.join-queue`, "Runs join the queue", on unless the definition says `join_queue: false`; continuity; catch-up; manual location; local clones; executable; and Show definition with Copy), "Save", "Cancel" and "Delete" with "Confirm delete". With a guard, the Next runs label reads "Next checks".
- Where people see and steer runs: each run is an agent tile on the automation's launch desktop, marked ⚡ in the sidebar. In desktop flow, agents of the automations queue on unslotted desktops that hold only them (a shell split beside one counts with it) sit in the sidebar's Automations section (`sidebar.automations.section`), with waiting and working rows listed first, finished rows folded under `sidebar.automations.finished`, a waiting chip (`sidebar.automations.needing`) that opens the oldest owed turn, and `sidebar.automations.all` to open the drawer; the collapsed rail folds them into a single ⚡ chip (`rail.automations`). Agents on a numbered desktop, or on a desktop that also holds another agent or a tile, stay under that desktop in Desktops, and so does a run that joins the queue. In queue flow, the queue sidebar has a flat Automations section (`queue.runs`) that lists the automations queue, with active rows directly visible (`queue-run.<session>`), finished off-screen runs folded under `sidebar.automations.finished`, a waiting pill (`queue.runs.needing`) and `queue.runs.all` to open the drawer; the queue bar counts them in `queue-bar.runs`.
- Settling a turn of the automations queue, in either flow: ⌘⇧E, the palette's "Settle this agent" and the ✓ on the run's sidebar row. The recipe for them is in [queue-flow.md](queue-flow.md).
- Their own shell: `attn automation`, below.

### Agents

- `attn automation` (`cli/attn/src/commands/automation/`, `internal/catalog/content/automation.yaml`): `validate --file`, `apply --file` with `--launch-desktop` and `--desktop-name`, `list`, `show <id>`, `run <id>` with `--input-file`, `--pr-url` or `--request-id`, `runs <id>`, `enable <id>`, `disable <id>`, `delete <id>`, `cleanup <id>`, and `set <id>` with `--launch-desktop` or, repeated, `--path <field>=<path>` (`location.path`, `repository_sources.default.path`, `repository_sources.overrides.<repository>.path`, `launch.executable`; the home's fix list in [outposts.md](outposts.md) prints these commands). `--profile` on each. Every command prints JSON, except `show`, which prints YAML unless `--json` is given. When `agent_tools_enabled` is on, each is also the tool `automation_<verb>`, which takes the definition as text and the run input as an object. `automation_run` answers once the run is recorded, pending, and `automation_runs` shows how its delivery went; the CLI waits until the run's session is launched. The launch desktop is in [desktops.md](desktops.md).
- Prompts: a run's opening carries the delegation identity, the automation's prompt, the seed the run reports to with that seed's checks or the sentence saying the seed has none, for a run whose automation has `join_queue` false when the run starts the instruction to close itself when its result needs nothing from the user, and, for a pull request, the pull request's identity and the untrusted-data rules (`internal/prompts/content/delegation/identity.md`, `seed.md`, `seed-checks.md`, `seed-no-checks.md`, `internal/prompts/content/automation/target.md`, `data.md`, `local-review.md`, `close-when-done.md`, `close-when-done-tools.md`, `end-turn.md`). A later occurrence that reaches a kept agent's session rings it on the seed, and the occurrence's note there carries the same choice for `join_queue` at that occurrence: the close-yourself instruction when false, the line not to close itself when true, and in both the instruction to open its turn when the result needs the user, because the ring's stop opens no turn (`occurrence-note.md`, `in-queue.md`, `open-turn.md`, `open-turn-tools.md`).

### Triggers

- A schedule comes due: the scheduler checks every minute. With `trigger.guard`, the scheduler first runs the command in the automation's folder and starts a run only for new output (`internal/daemon/automations_schedule.go`).
- Someone requests the user's review of a pull request on GitHub. The next pull request refresh starts a run. A changed head or a withdrawn request settles the run (`internal/daemon/automations_github.go`).
- Every hour, a background job prunes each automation's settled runs past `ATTN_AUTOMATION_RETENTION_KEEP` and `ATTN_AUTOMATION_RETENTION_MIN_AGE`, with their clean worktrees and occurrence files. It keeps dirty worktrees and the runs of live or continuing sessions (`internal/daemon/automation_retention.go`). `ATTN_AUTOMATION_RETENTION_SWEEP_INTERVAL` shortens the wait.
- A run's outcome, and its work becoming ready, are seed updates for whoever watches the run's seed ([garden.md](garden.md), [inbox.md](inbox.md)).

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

- Trust the run folder in Codex. A Codex run in a folder no agent has worked in fails with `no agent has worked in <dir> ... and Codex does not trust it`. Start a session there and send it one prompt, so a conversation starts: `wsctl add-session --cwd $R --agent codex --label trust-run --id trust-run --place`, find its terminal in `wsctl list`, and run `wsctl input --id <terminal> --text "hello" --enter`. The prompt has to be typed: Codex trusts a folder only after a conversation starts in it. The drawer's "Trust folder in Codex" button on a failed run opens such a session and leaves the typing to you. Wait until `./attn agent peek trust-run` no longer shows `working`.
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
- **Read the guard in the drawer.** Open the drawer with `titlebar.automations` or the palette. After each check, `automations.guard.<guard-id>` reads `Guard: ` with `launched`, `unchanged`, `empty` or `failed`, when it was checked, and its count of checks since the last run. A failed check also shows `automations.failure.<guard-id>`, named "Failed", and its reason in `automations.guard-error.<guard-id>`. The `native-automation-form` scenario shows a guarded schedule's checks in the drawer.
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
- **A run that closes itself.** Apply a definition with `join_queue: false`, `continuity: singleton` and `schedule: {cron: "@every 25s", time_zone: UTC}` in a run folder whose fixture's first turn matches `close yourself if the result needs nothing from the user`, captures `seed \`(s-[a-z0-9]+)\``, and runs `seed harvest {{seed}} -m …` then `agent close --self -m …` as `attn` actions, with `"resumable": true`. Set `ATTN_AUTOMATION_SCHEDULE_INTERVAL=1s` before the daemon starts. After the first run, `./attn session show <session>` reads `closed … by itself` with the reason, `./attn automation runs <id>` reads `delivered` and the seed is harvested. The next occurrence replants and tends the same seed and reopens the same session on its conversation. Pressing the closed run's `automations.run-open.<run>` in the drawer reopens its session on its conversation and opens it, as `./attn session reopen <session>` and the ledger's Reopen do. `internal/daemon/automations_queue_wire_test.go` checks which runs get the instruction, which a kept agent reads after `join_queue` flips, and that a kept agent following a quiet occurrence's note opens its turn or closes itself.
- **Message a crew member.** Run `./attn crew create Wren --agent claude` and `./attn crew set Wren --cwd $C`. Write `$P/member.yaml` with `name: Drive member`, `trigger: {type: manual}`, `member: Wren` and a `prompt`, and no `launch` or `location`. `./attn automation validate` prints `{"valid": true}`, `apply` prints the definition with `"member": {"name": "Wren", "ref": "member:wren"}`, and `./attn automation show <member-id>` prints `# Messages: Wren (member:wren)` and `member: member:wren` in the YAML. After `./attn crew rename Wren Ivy`, applying that YAML again keeps `"ref": "member:wren"` and names Ivy. With Wren between sessions, `./attn automation run <member-id>` prints the run `delivered` with `member` and no `seed_id` or `session_id`. Re-read `./attn crew list --json` until Wren has a `binding_session`: `./attn agent peek <session>` shows the inbox doorbell, and `./attn agent inbox --session <session>` prints `🔔 The automation "Drive member", which the user set up, ran and sent you this message:`, the prompt, and the path of the run's occurrence file as untrusted data. Run it again with Wren in session: Wren's session stays the same and the inbox prints the next message. File Wren's letter with `./attn handoff -m "…" --session <session>` and run it again: a new session starts for the message. A snoozed session gets it the same way. After `./attn crew retire Wren`, `run` exits 1 with `Wren is retired, so the message was not delivered`, `runs` lists that run `failed`, and `validate` exits 1 with `member: Wren is retired`. For a schedule, set `ATTN_AUTOMATION_SCHEDULE_INTERVAL=1s` before the daemon starts and apply `schedule: {cron: "@every 3s", time_zone: UTC}` with `catch_up: skip`: each occurrence is a `delivered` run naming Wren. `internal/daemon/automation_member_wire_test.go` drives the same cases.
- **Proof.** In `$P`, keep each `./attn` command's output and exit code, `./attn automation runs <id>` after each run, `./attn agent peek <session>`, `bridge state '{"of":"automations"}'` after each drawer and form action, `bridge state '{"of":"desktops"}'` after each next-run press, and `bridge tree` with the drawer and the form open. Capture `bridge shot '{"path":"<P>/automations-drawer.png"}'` and `<P>/automations-form.png`, where `<P>` is the folder's path written out. Name each file for its way in, such as `automations-drawer-run-now-state.json`.

## Contexts

- **Durability across restarts**: definitions, occurrences and runs are the daemon's records, and runs' sessions come back like any session. After downtime, a schedule with `catch_up: latest` starts the latest missed occurrence and one with `skip` waits for the next.
- **Linux**: `attn automation` works the same where the daemon and CLI run on Linux. `session.nextRun` is Ctrl+Alt+J there (`LINUX` in `native/crates/attn-app/src/keymap.rs`).
- **Outposts**: a definition has no host. Its runs start on the home's machine.
- **Profiles**: an automation belongs to the profile that applied it, and its runs, seeds and launch desktop stay there. Outside attn, `--profile` picks the profile on every verb.
- **Performance and idle cost**: the scheduler runs once a minute whether or not anything is due. A cleanup removes the worktrees of finished runs. Until then, the worktrees stay on disk.
- **Harnesses**: `launch.driver` picks claude, codex or sigma, with `model`, `effort`, `executable` and, for claude only, `advisor` (`agent "codex" takes no advisor model` otherwise); a plugin driver is refused. A Sigma run starts its conversation with approvals `auto`. The forms offer only claude and codex. The run's agent gets the same opening in every harness.
- **Keyboard and native input**: ⌘⇧J and the palette reach the turns of the automations queue. The drawer and the form are pointer-first, and their controls take Tab and Enter like any form.
- **Compatibility across versions**: a definition carrying `enabled` is refused with `enabled is managed outside the spec; use 'attn automation enable' or 'attn automation disable'`, and one carrying `policy` with `policy has been removed; scheduled triggers take continuity and catch_up directly`. Unknown fields are refused by name.
- **Flow**: in both flows, the automations queue holds the runs of automations whose `join_queue` is false and every agent delegated from them, as the daemon's `automations_queue` says. Runs of any other automation, and their delegates, are ordinary agents of the queue. In queue flow, the queue sidebar shows the automations queue in a flat Automations section (`queue.runs`, finished off-screen rows folded under `sidebar.automations.finished`), and the queue bar counts its rows and owed turns. Superseded singleton sessions stay in run history, and their owed turns still count for ⌘⇧J. In desktop flow, agents of the automations queue on unslotted desktops that hold only them collect in the sidebar's Automations section (`sidebar.automations.section`, finished rows folded) and collapse to one ⚡ chip in the rail (`rail.automations`). Agents on numbered desktops, or on desktops that also hold another agent or a tile, stay under that desktop, marked ⚡ when they are runs. Settling in desktop flow never moves the user.
- **Accessibility**: each row's blank stretch selects the row on a click but is hidden from VoiceOver, which reaches the row through `automations.select.<id>`. The time zone field names the highlighted zone as its active descendant, and the suggestion popup's body is not a control.

## Tests

- Wire: `native/crates/attn-app/tests/wire/automations.rs`, `native/crates/attn-app/tests/wire/automations/form.rs`, `native/crates/attn-app/tests/wire/automations/runs.rs`, `internal/daemon/automation_*_wire_test.go`, `internal/daemon/automations_queue_wire_test.go` (`automations_queue` on runs and delegates, and the Sessions data set's turns), `internal/daemon/agent_tools_automation_wire_test.go` (each `automation_<verb>` tool, a second profile's caller, a tool run delivered after its answer, an id below 1), `internal/daemon/automation_wire_test.go`, `internal/daemon/automations_test.go`, `internal/daemon/garden_profile_automations_wire_test.go`, `internal/daemon/sigma_wire_test.go` (a Sigma run).
- Stack: `cmd/attnd/automation_profile_stack_test.go`, `internal/daemon/automation_codex_launch_stack_test.go`.
- Scenario: `native-automation-form`, `native-automation-surface`.
- Kernel: `internal/automation/automation_test.go`, `internal/automation/schedule_test.go`, `internal/store/automations_test.go`.

## Gotchas

- A run that messages a member reads `delivered` once the message is in the member's mailbox, before any session of the member reads it. Prove it by the member's inbox. Its `member.session_id` is the member's current session, not the one that read the message.
- A mail start needs the shared PTY host. Build it with `make build-pty-host` before `write-env.sh`, as [../SKILL.md](../SKILL.md)'s Launch does, or the member's session is refused with `the shared terminal host is unavailable` while the run still reads `delivered`.

- `location.path` must be an absolute folder that exists. Write the definition with the path filled in, as the heredoc above does. attn refuses `~` and relative paths.
- The run's agent reads its fixture from `location.path`. For a review request the worktree is the folder, so a fixture has to be committed in the repository for the mock to say anything. Without a committed fixture, the run still delivers, silently.
- A run needs the user only while it is owed a turn: its agent has stopped and the turn is not snoozed. ⌘⇧J skips a run that is still working and a run the user snoozed.
- Schedules fire on the minute tick. A run within seconds is not expected. `ATTN_AUTOMATION_SCHEDULE_INTERVAL`, set before the daemon starts, shortens the tick.
- Allow for the tick and launch when waiting for another occurrence. A live baseline created consecutive occurrences 66 seconds apart. A one-minute deadline expired just before the second appeared. The recipe allows two minutes for each occurrence.
- A review run fires on the next pull request refresh (`wsctl refresh-prs`), not when the mock GitHub changes. The mock lists `owner/repo#42` only after `/__control/head` names a commit.
- The first GitHub observation after applying or enabling an automation records existing review requests without starting runs. Drive a new request after that observation, as the withdraw-and-request sequence above does.
- Turning an automation off cancels its runs whose agent has not started. A run whose agent already started stays `pending` until its first turn or exit, and a delivered run keeps its session.
- A Codex run starts only in a trusted folder. A folder is trusted when an agent session in the automation's profile worked in it, anywhere in its repository, or in another checkout with the same `origin`. A folder is also trusted when Codex already trusts it. Elsewhere the run fails before Codex starts and says why. On a fresh instance, work in the run folder first, or save the folder as trusted in the instance's Codex config (the trust entry in `docs/guide/reference/automations.md`).
- A Claude run starts only when Claude trusts the folder or its repository, or when a session in the profile started a conversation in a repository with the same `origin`, on any machine. Elsewhere the run fails before Claude starts and says why. On a fresh instance, save the run folder in `.claude.json` with `hasTrustDialogAccepted`.
- A Codex run whose agent sits on a modal or bootstrap screen stays `pending`, across daemon restarts, until the agent starts its first turn or exits. A Sigma run stays `pending` the same way until its server reports the conversation.
- A mock conversation is resumable only when its fixture says `"resumable": true`, as the run folder's does. Without that setting, closing a singleton's session leaves nothing to resume, and the next occurrence starts a fresh session and seed instead of reopening it.
- When you close a session, attn keeps a copy of the session's conversation, so deleting a mock transcript after a close does not make the singleton unresumable. Stop the session with `wsctl kill-session` instead, then delete the transcript. The wire test `TestAnUnresumableSingletonStartsFreshAndAClosedOneResumesItsConversation` drives both cases.
- Guards run through `/bin/sh -c` with the login-shell environment. A pipeline reports the last command's exit status. Capture first, as in `refs=$(git ls-remote origin refs/heads/main) && printf '%s\n' "$refs" | awk '…'`, so a failed first command reads `failed` instead of `empty`.
- A guard fails at 60 seconds or more than 65536 stdout bytes. `show` and `list` name the limit. Failure detail keeps the last 2048 stderr bytes. These tripwires allow commands measured at 1.09–2.01 seconds and outputs of 15–41 bytes.
- When a guard prints nothing, attn forgets the handled output. A failed check keeps the handled output. After a failed or cancelled run, or a change of the guard command, the same output launches a run again. Disabling and then enabling an automation keeps the latest check.
- Skipped checks have no run. `checks_since_run` counts checks since the last launch and resets when a new run is claimed.
- A run started with the drawer's "Run now" or `attn automation run` skips a guard, starts its own session, and leaves the schedule's cursor, the singleton and the guard's handled output alone. An automation with a pull request worktree refuses a run without one, naming `--pr-url`. `--pr-url` also needs a `repository_worktree` location, and refuses with `a pull request runs only an automation whose location is repository_worktree` otherwise.
- Working but wrong: a run reads `delivered` once its agent starts its first turn (Codex), its server first reports the conversation (Sigma and other server-linked harnesses), or its session starts (other harnesses), whatever the agent does next. A fixture that matches nothing in the opening leaves a delivered run silent. Prove a run by its agent's screen, not by the run's state.
