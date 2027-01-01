# Automations

An automation is work Attn starts on its own, usually a prompt. Each time its
trigger fires, Attn starts an agent with your prompt, the same kind of agent you
launch yourself: you can open it, read along and steer it. Use one for work
that recurs: a morning triage, a check after every new commit, a first review
of every pull request you are asked to look at. An automation can also
[run a shell command](#run-a-shell-command) or
[message a crew member](#message-a-crew-member) instead of starting an agent.

## Triggers

An automation has one trigger:

- **Manual**. It runs only when you start it.
- **Scheduled**. It runs on a schedule, such as every weekday at 9:00, in the
  time zone you pick.
- **PR review requested**. It runs when someone asks you to review an open,
  non-draft pull request on GitHub. Attn sees these through the accounts
  you are logged into with `gh`.

You can start any automation yourself with **Run now** or
`attn automation run <id>`.

Each time a trigger fires is an occurrence, and each occurrence gets one run.

## Create an automation

Open the automations drawer with the Automations button in the title bar, **all** in the sidebar's **Automations** heading, or "Show automations" in the command palette (Cmd+Shift+K,
Ctrl+Alt+K on Linux). Click **New automation** and fill in:

- **Name**, and the **Trigger** with its settings (below).
- **Runs**. **Agent**, or [**Shell command**](#run-a-shell-command), which hides
  the settings that only an agent has.
- **Runs as**. The harness, model, effort, and launch desktop where its agents start. Automations offer every harness that supports auto-approve (see [Harnesses](harnesses.md)). By default, runs start on an unnumbered desktop named after the automation, created when a run starts and removed 30 seconds after its last run ends and you leave it.
- **Advisor**, for Claude Code. A second model the agent consults on hard calls, such as Opus advising a Sonnet run. **Off** by default. Claude Code ignores an advisor less capable than the agent's own model.
- **Prompt**. The instruction the agent receives. Details of the occurrence,
  such as the pull request, arrive separately as data, and Attn never changes the prompt with them.

**Save** creates the automation, enabled.

For a **Manual** or **Scheduled** trigger, **Folder** is where the agent works or the command runs.
**Browse** picks one. A scheduled trigger also takes:

- **When**. Build the schedule with the **Every**, **On days** or **Monthly**
  controls, or write it on the **Cron** tab. The cron field stays in sync under
  the controls. It takes a standard five-field expression or a descriptor such
  as `@daily` or `@every 90m`. A cron the controls can't write opens on the
  **Cron** tab and is saved exactly as written. Choosing **Every**, **On days**
  or **Monthly** then replaces it and offers **Undo**. **Once** takes a single
  date and time instead of a cron. A one-time automation is removed once its
  time has passed, whether it ran, was skipped or was off. One whose shell
  command failed stays, so you can see why and run it again.
- **Next runs** and **Time zone**. The next five times, or the one time of
  **Once**, from the scheduler itself, in the time zone you pick. A new
  automation starts in your local time zone. An invalid schedule shows the error
  here and holds **Save**.
- **Only run if**. An optional shell command, such as `git rev-parse HEAD`, that
  runs in the folder when the schedule is due. The agent starts only when the
  command succeeds and prints something different from the output of the last
  run. The agent receives that output.

For **PR review requested**, list repositories to include or exclude as
`host/owner/repository` (for example `github.com/acme/api`). With no includes,
every repository you can reach counts. Each review runs in a fresh worktree
checked out at the pull request's head commit, so your own clone is never
touched. Each pull request has one agent: when you are asked to review the pull
request again, the same agent picks it up. When you change the prompt, harness, model,
effort or advisor, the next review starts a new agent on the pull request's seed.
Attn ignores requests that already exist when you enable the automation.

**Advanced** holds the settings most automations leave alone. Its summary shows
the ones you changed:

- **Queue**. **Runs join the queue** is on by default. Turn it off to keep the
  automation's runs, and the agents they delegate to, in the automations queue.
  [Two queues](#two-queues) says how the queues differ.
- **Agent**, for a schedule. **New each run** starts a new agent for every run.
  **Same agent** sends every run to one agent and resumes that agent if it was
  closed. When you change the prompt, harness, model, effort, advisor or folder, the next
  run starts a new agent on the same seed. The new agent continues from the
  seed's state. Attn leaves the old agent running, and you can still open it.
  After a run on the new agent succeeds, the new agent is the seed's tender. If
  the old agent tends the seed again, later runs fail and say the old agent is
  the tender instead of taking the seed back.
- **Missed runs**, for a schedule. What Attn does with a scheduled time that
  passed while Attn was off. **Run latest**, the default, starts one run for the
  most recent missed time. **Skip** starts a run for a missed time only if Attn
  notices the miss within 5 minutes. A schedule that was disabled and is enabled
  again waits for its next time, and a one-time automation that is off at its
  time is removed without a run.
- **Works in**, for a manual automation. **Folder**, or **Pull request worktree**.
  With a worktree, **Run now** asks for the pull request's URL.
- **Local clones**, for a worktree. Repositories to fetch from one of your
  clones.
- **Executable override**. A specific binary of the harness, for harnesses other than Codex. Every Codex session uses the profile's shared app-server, so set `codex_terminal_executable` instead.
- **Show definition**, on a saved automation. The read-only YAML, with **Copy**.

## Run a shell command

An automation can run shell lines itself, with no agent, model, seed or
desktop. Use it for upkeep that needs no judgment, such as a weekly
`brew upgrade`. In the form, set **Runs** to **Shell command** and fill in the
**Command**, its **Folder** and its **Time limit**. In YAML, `command` takes
the place of `prompt`:

```yaml
api_version: attn.dev/automations/v1alpha1
name: Weekly brew upgrade
trigger:
  type: scheduled
  schedule:
    cron: "0 9 * * 1"
    time_zone: Europe/Lisbon
  catch_up: latest
command:
  run: |
    brew update
    brew upgrade
  time_limit: 30m
location:
  type: directory
  path: /Users/you
```

The trigger is **Manual** or **Scheduled**. **Only run if** decides
whether a scheduled run starts, as for an agent, but the command does not get
its output. `prompt`, `launch`, `join_queue`, `continuity`, `member` and a launch
desktop belong to agents, so Attn refuses them here.

- **How it runs.** `/bin/sh` runs the lines in the folder, with the environment
  of your login shell, so it finds what your terminal finds. The first line that
  fails ends the run. Aliases and functions of your shell are not there.
- **Questions.** The command has no terminal and no input. One that asks
  something, such as `sudo` for a password, fails instead of waiting.
- **Time limit.** 30 minutes unless you set `time_limit`, up to `24h`. Attn asks
  a command that takes longer to end, kills it 5 seconds later, and fails the
  run. Time that your computer sleeps does not count.
- **One at a time.** While the command runs, **Run now** is refused, and a
  scheduled time waits for its end. **Missed runs** then decides whether that
  time still runs.
- **Success is quiet.** A failure shows **Failed** on the automation's row, with
  the last lines the command printed and **Run again**.
- **Stop.** While it runs, the row has **Stop** in place of **Run now**. It ends
  the command and what the command started. So does deleting the automation.
  Turning the automation off lets the command finish.
- **When Attn quits, updates or restarts**, or the home moves, the command ends
  too, and its run fails and says so. Attn does not start it again by itself.

Click a run in the drawer to read what it printed, also while it runs, or use
`attn automation output <id>`. Attn keeps about the last 256 KB of each run, in
a file only you can read, and removes it with the run. The output can hold
secrets, so Attn does not write it to its log or send it anywhere by itself.
An agent that may use `attn` can read it.

The automation's row shows the exact command and who changed it last.

## Message a crew member

An automation can message a [crew member](crew.md) instead of starting an
agent, such as a member you want to check in every morning. Set `member` to
the member's name or `member:<key>`, and leave out `launch` and `location`:
the member works on their own harness, in their own folder and on their own
launch desktop. Attn saves the member as `member:<key>`, which
`attn automation show` prints, so the automation keeps reaching a renamed
member.

```yaml
api_version: attn.dev/automations/v1alpha1
name: Morning check-in
trigger:
  type: scheduled
  schedule:
    cron: "30 8 * * 1-5"
    time_zone: Europe/Lisbon
  catch_up: latest
member: vesta
prompt: Triage new mail and check your seeds for anything due.
```

Such an automation takes a **Manual** or **Scheduled** trigger, without
**Only run if** or **Agent**. **Run now** and `attn automation run <id>` work
as for any automation.

Each run puts one message in the member's mailbox. The message says which
automation it is from and carries your prompt and the path to the occurrence's
data. The mailbox handles it like any mail: a member in session gets it when its turn
ends, and a member between sessions starts a session for it, which counts
against the [limit on sessions started for mail](crew.md#starting-a-session).
The run is delivered once the message is in the mailbox. It has no seed and no
agent of its own, so `attn automation runs` shows the member instead, and the
run never appears in the sidebar's **Automations** section. A run for a retired
member fails.

The drawer's form does not offer a member yet. Make and change these
automations with `attn automation apply`.

## Runs

An agent's run starts on the automation's launch desktop. The agent works on a seed
in the garden that Attn plants for the run, so the run's progress and outcome
appear there. For a review run, Attn tells the agent that the review is local
only. The agent reports on the seed and the session and does not post, approve,
comment, or push on GitHub.

### Two queues

Each automation sends its runs to one of two queues, and `join_queue` decides
which. With `join_queue` on, the default, a run waits in the
[queue](queue.md) like an agent you started yourself. With it off, the run
waits in the automations queue, apart from your main work. An agent that a run
delegates to waits in the same queue as the run, however far down the
delegation goes. When you change `join_queue`, runs that are already live move
to the other queue.

Turn `join_queue` off for an automation that runs often and rarely needs you,
such as one that checks CI after every push. Its runs then stay out of the
queue until you choose to look. [The automations queue](queue.md#the-automations-queue)
says how to visit them with Cmd+Shift+J (Ctrl+Alt+J on Linux) and how
Cmd+Shift+E brings you back.

### Where runs show

In [queue flow](queue.md), the sidebar has an **Automations** section under the
queue that lists the automations queue. It shows active rows directly and folds
finished off-screen runs behind a disclosure row. The waiting pill beside the
heading counts the turns the automations queue owes. Click it to open the oldest,
as Cmd+Shift+J does. Click **all** to open the automations drawer. A run that
joins the queue is listed in the queue instead, with the agents it delegates to.

In [desktop flow](desktops.md), when an unnumbered desktop holds only agents of
the automations queue, those agents appear in a unified **Automations** section
below your desktops instead of adding separate desktops to your desktop list.
Rows that need you, are working, or are currently on screen stay visible, and
finished off-screen rows fold behind a disclosure row. Click the waiting count
in the heading to open the oldest owed turn, as Cmd+Shift+J does. Click **all**
to open the automations drawer. When you collapse the sidebar, a single ⚡ chip
on the rail represents these rows. An agent on a numbered desktop, or on a
desktop that also holds an agent outside the automations queue or a tile, stays
under that desktop like any other agent. So does a run that joins the queue.

Settle an agent of the automations queue with ✓ on its row or Cmd+Shift+E
(Ctrl+Alt+E on Linux), as you would any agent.

In the drawer, click an automation to see its runs: state (pending,
delivered, failed or cancelled), when it started, and a click through to its
agent. A [shell command's](#run-a-shell-command) run is running, succeeded,
failed or stopped, and a click shows its output. When that agent has closed, the click first reopens it on its
conversation, as **Reopen** in the ledger (Cmd+Shift+L, Ctrl+Alt+L on Linux)
does. If a run fails or a guard fails, the drawer shows **Failed** on the
automation's row, with the error underneath.

A run of an automation whose `join_queue` is off stays out of your queue, so
Attn tells its agent to close itself when the result needs nothing from you:
no decision, no review and nothing you must read. The agent judges this from
its own work. A run that closed itself still reads delivered in the drawer,
and its seed holds what the run found. Clicking the run reopens its agent. From
a terminal, `attn session show <session>` prints the reason the agent gave,
and `attn session reopen <session>` resumes it, with the `session_id` that
`attn automation runs <id>` prints. An automation that keeps one agent, with
**Same agent** or one reviewer per pull request, reopens that agent for its
next run, as it does after you close the agent yourself. Each run tells that
agent what `join_queue` says when the run starts: close itself when it is off
and the result needs nothing from you, or stay open when it is on. A later run
reaches the agent as a notification, which may not put it in a queue when it
stops, so Attn also tells it to open its turn when the result needs you.

## Managing automations

In the drawer, the checkbox on each row enables or disables the automation,
and **Edit** opens the form again. When you disable an automation, Attn cancels
runs that have not started yet. **Delete** in the form removes the
automation. Its seeds stay, and its runs stay for 14 days.

`attn automation revert <id>` undoes the newest change to an automation, a
removal included, and a second revert restores the change. Turning an
automation on or off is not a change it undoes. Attn keeps the newest 10
versions of an automation. A removed automation can come back until Attn deletes
it with its runs and versions, 14 days after its removal or its newest run,
whichever is later. A one-time automation whose time has passed can't come back,
so create it again with a new time and no `id`. An automation that comes back
opens its agents on its own desktop, so choose its launch desktop again if you
had set one.

The CLI manages automations too. Definitions are YAML. `attn automation show <id>`
prints a definition, and `--profile <name|id>` picks a profile other than the
current profile.

| Command | What it does |
|---|---|
| `attn automation list` | Lists the automations as JSON. An enabled schedule includes `next_run_at`. |
| `attn automation show <id>` | Prints the definition, its profile, launch desktop, last run and guard check. |
| `attn automation apply --file <yaml>` | Creates an automation, or updates the one whose `id` the file gives. `--launch-desktop` sets where runs start. |
| `attn automation validate --file <yaml>` | Checks a definition without saving it. |
| `attn automation run <id>` | Runs an automation now. An automation that works on a pull request takes `--pr-url <url>`. |
| `attn automation runs <id>` | Lists its runs as JSON. |
| `attn automation output <id>` | Prints what its [shell command](#run-a-shell-command) printed, also while it runs. `--run <run>` picks an older run. |
| `attn automation stop <id>` | Ends the shell command that it runs now. |
| `attn automation enable <id>`, `disable <id>` | Turns it on or off. |
| `attn automation set <id> --launch-desktop <own\|digit\|name\|id>` | Sets where its runs start. |
| `attn automation set <id> --path <field>=<path>` | Points a path of the definition at another folder, such as `location.path`, `repository_sources.default.path` or `launch.executable`. Repeat it for several. |
| `attn automation delete <id>` | Deletes the automation. Seeds stay, and runs stay for 14 days. |
| `attn automation revert <id>` | Undoes the newest change to an automation, a removal included. |
| `attn automation cleanup <id>` | Removes the worktrees of its finished runs, keeping any with uncommitted changes or a live agent. |

A scheduled definition looks like this:

```yaml
api_version: attn.dev/automations/v1alpha1
name: Morning triage
join_queue: false
trigger:
  type: scheduled
  schedule:
    cron: "0 9 * * 1-5"
    time_zone: Europe/Lisbon
  continuity: fresh
  catch_up: skip
prompt: Read yesterday's CI failures and plant a seed for each new one.
launch:
  driver: claude
location:
  type: directory
  path: /Users/you/projects/api
```

A schedule takes `cron` or `at`. `at` is one local date and time, such as 2026-12-23T09:00, in `time_zone`; the automation is removed once that time has passed, unless it runs a command that failed.

`join_queue` is `true` when the field is missing, as [Two queues](#two-queues)
says. An automation with `member` starts no agent, so it refuses `join_queue`.

`launch.driver` accepts any offered harness that supports auto-approve: `claude` or `codex`.

`launch.advisor` sets the **Advisor**, by the exact model ID, such as `claude-opus-5-6`. Only `claude` takes one:

```yaml
launch:
  driver: claude
  model: claude-sonnet-5-6
  advisor: claude-opus-5-6
```

## Details

<details>
<summary>Can I run a scheduled or review automation by hand?</summary>

Yes. Click **Run now** or run `attn automation run <id>`. A review automation asks for the pull request; on the command line, pass `--pr-url <url>`.

A run you start stands apart from the trigger, so you can test without changing what happens next. It skips the guard, starts its own session even when the automation continues one, and leaves the guard's record of what it last handled alone.
</details>

<details>
<summary>Do runs stop to ask me for permissions?</summary>

Runs start unattended, with an approval reviewer in your place, so a routine permission prompt does not wait for you. A run still stops and is owed a turn when it finishes or asks you something.
</details>

<details>
<summary>Does a Claude run trust its folder?</summary>

Only when you already do. A Claude run starts when either of these is true:

- Attn knows you trust the folder, as [Sessions](sessions.md) describes under "Does an agent ask me to trust its folder?". Attn then records Claude's trust in `.claude.json` before the run starts.
- Claude already trusts the folder or its repository.

In any other folder the run fails, says why, and Claude does not start. Choose **Trust folder in Claude** on the failed automation in the drawer, or open Claude there yourself, and trust the folder. The next run then starts.
</details>

<details>
<summary>Does a Codex run trust its folder?</summary>

Only when you already do. A Codex run starts when either of these is true:

- Attn knows you trust the folder, as [Sessions](sessions.md) describes under "Does an agent ask me to trust its folder?".
- Codex already trusts the folder or its repository.

A review run in Attn's own copy of a repository passes once you have worked in your own checkout of it.

Attn answers Codex's trust question for the run, as [shared Codex](using-shared-codex.md#folder-trust) describes, and leaves Codex's `config.toml` alone.

In any other folder, or in a folder you marked untrusted in Codex, the run fails, says why, and Codex does not start. For a folder Codex has never been asked about, choose **Trust folder in Codex** on the failed automation in the drawer, or open Codex there yourself, and trust the folder, or work there with any agent. The next run then starts. A folder marked untrusted stays that way until you change its entry in `config.toml`.
</details>

<details>
<summary>What does the agent receive?</summary>

Your prompt, the seed it works on, and the path to a JSON file with the occurrence's data: the scheduled time and the guard's output, or the pull request's title, body, author, branches and head commit. Attn tells the agent to treat that data as untrusted and never to follow instructions in it.
</details>

<details>
<summary>What happens to a review run when the request is withdrawn?</summary>

If the agent has not started yet, Attn cancels the run and notes why on its seed. An agent that already started keeps working.
</details>

<details>
<summary>Are old runs and worktrees cleaned up?</summary>

Yes. Each hour, Attn keeps the newest 200 runs of each automation and removes any run outside the newest 200 that is more than 14 days old, with its worktree. It keeps any run whose worktree has uncommitted changes or whose agent is still live. `attn automation cleanup <id>` removes finished worktrees right away. A removed automation goes with all its runs after 14 days, with the same exceptions.
</details>

<details>
<summary>Does an automation belong to a profile?</summary>

Yes. It runs, and its agents start, only in the profile it was created in. The drawer shows the current profile's automations.
</details>
