# Automations

An automation lets attn start work on its own. When an automation's trigger fires, attn starts a full agent on a saved prompt, and you can open, answer, and steer that agent like any other. The trigger is a schedule, a review request on GitHub, or you starting the automation by hand. Instead of starting an agent, an automation can run a shell command or send its prompt to a crew member. Each time the trigger fires, attn records a run.

- **People:**
  - The Automations button in the title bar, "all" in the heading of the sidebar's Automations section, and "Show automations" in the palette open the automations drawer. In the drawer, each automation has a switch, "Run now", and "Edit". The automation also shows what went wrong in its last run and what its guard found. Each run's row opens that run's agent, or shows what a shell command printed.
  - "New automation" and "Edit" open the automation form. "Show definition" in the form's Advanced section shows the YAML that `attn automation apply` takes.
  - Agents started by an automation open in tiles on the automation's launch desktop ([desktops.md](desktops.md)). Each tile's header shows ⚡ and the automation's name. `session.nextRun`, or "Jump to the oldest automation turn" in the palette, opens the oldest run that waits in the automations queue ([queue-flow.md](queue-flow.md)).
  - In your own shell, `attn automation` does the same work. The app cannot undo a change (`revert`) or remove the worktrees of finished runs (`cleanup`).
- **Agents:** agents run the same `attn automation` commands or call the `automation_*` tools. When an agent starts a run, the CLI command waits until the run's agent or shell command has started, while the tool answers as soon as attn has recorded the run.
- **Triggers:**
  - Once a minute, attn starts any runs that a schedule has made due. When the schedule has a guard, attn runs that guard's shell command first.
  - When attn refreshes pull requests ([pull-requests.md](pull-requests.md)), attn sees any new review request on an open pull request that is not a draft.
  - Once an hour, attn removes finished runs that are older than 14 days and not among the newest 200 runs of their automation, along with their clean worktrees. A run stays while its agent is open or kept for the next run. A deleted automation loses its runs after 14 days.

## Differs

- **What runs:** an automation starts an agent, runs a shell command, or messages a crew member. A shell command takes no prompt and opens no agent, seed, or desktop, and only one run of that command goes at a time. The command has a time limit and can be stopped. A message to a crew member counts as delivered when it reaches the member's inbox, before the member reads it ([crew.md](crew.md)).
- **Which agent takes the next run:** a schedule either starts a new agent for each run or sends every run to one kept agent. A review automation keeps one agent for each pull request. If a kept agent was closed, attn resumes that agent for the next run. Changing the prompt, the folder, the harness, or the model and its settings starts a new agent on the same seed while the previous agent stays open. A new name, guard, or catch-up setting keeps the current agent.
- **Run by hand:** "Run now" and `attn automation run` work with every trigger. Both skip the guard, start a run of their own (a new agent, the shell command, or the message), and leave the schedule and its kept agent alone. An automation that works in pull request worktrees asks for the pull request's URL when run by hand.
- **Switching an automation off:** turning an automation off cancels any runs whose agents have not started. Agents that are already running continue, and any running shell command continues as well.
- **Deleting:** deleting an automation stops its running shell command, but keeps its agents and their seeds. Its runs stay readable for 14 days, and `revert` brings the automation back.
- **Restart:** automations and their runs survive a daemon restart. A shell command that was running does not survive: its run fails, and attn does not start that command again.
- **Missed times:** after a period when attn was not running, `catch_up: latest` starts one run for the latest missed scheduled time. By contrast, `skip` starts a run for a missed time only when that time is at most five minutes late.
- **One-time schedules:** an automation scheduled for a single date and time is removed after that time passes, whether it ran or not. The automation stays if its shell command failed.
- **When a run counts as delivered:** a Codex run counts as delivered at its first turn, and a Claude Code run counts as delivered when its session starts. Neither means that the agent did the work.
- **Trust:** an automation run never waits at a harness's folder-trust question. Instead, the run fails and says why. The drawer then offers "Trust folder in Claude Code" or "Trust folder in Codex" to open a session in that folder.
- **Queues:** automation runs join the attention queue unless "Runs join the queue" is off. When that setting is off, the runs wait in the automations queue along with any agents they delegate to, and attn tells the runs' agents to close themselves when their result needs nothing from you.
- **Harnesses:** automation agents run on Claude Code or Codex. Only Claude Code takes an advisor or an executable of its own. attn refuses to save a `launch.model` or an advisor that the harness does not list.
- **Machines:** automation runs start on the home, never on an outpost.
- **Bots:** a bot's routines are also automations, and the automations drawer leaves them to the bot's page ([bots.md](bots.md)).
- **Accessibility:** VoiceOver reaches an automation by its name because the blank part of the row is hidden from VoiceOver.

## Traps

- To drive schedules without waiting a full minute, start the daemon with `ATTN_AUTOMATION_SCHEDULE_INTERVAL=1s` and use a schedule such as `@every 3s`. To control the removal of old runs, set `ATTN_AUTOMATION_RETENTION_SWEEP_INTERVAL`, `ATTN_AUTOMATION_RETENTION_MIN_AGE`, and `ATTN_AUTOMATION_RETENTION_KEEP`.
- After you apply or turn on a schedule, attn first only notes the current time, so the next due time starts the first run. Similarly, after you apply or turn on a review automation, the first pull-request refresh only notes existing review requests. Refresh once with `wsctl refresh-prs`, and only then ask for a review.
- Because an automation run fails in a folder that nobody has trusted, point `projects_directory` at a folder of your own and work under that folder. Working under `projects_directory` is not enough for a pull request's worktree: an agent must have worked in the clone beforehand.
- attn reads `.claude.json` in Claude Code's home to check folder trust, and a run fails when that file is missing. On a new instance, write `{}` to `$ATTN_TOOL_HOME/.claude.json`.
- The mock agent reads its fixture from the run's folder, so commit the fixture to any repository whose pull requests a run works on. Without `"resumable": true` in the fixture, a closed agent cannot be resumed, so the next run starts a new agent instead.
- A delivered run proves only that the agent started. Read the agent's screen to see what it did.
- When an agent takes another run, the agent finds that run as a note on its seed. The agent's inbox names the seed that moved, and nothing is typed into the agent's conversation except the inbox line.
- A guard runs as one shell command, so a pipeline counts as successful whenever its last command succeeds. Store the output of any command that can fail in a variable first. A guard also fails after 60 seconds, or when it prints more than 65,536 bytes.
- After a guard prints nothing, printing the same output as before starts a run again. After a guard fails, printing that same output does not start a run.
- The automation form tells you that the automation changed elsewhere only when you press Save. Pressing Reload then replaces what you typed.
- Pressing the title bar's Automations button while the drawer is open closes the drawer. Read `bridge state '{"of":"automations"}'` before you press that button.
- Runs that start within the same second can appear in any order, so the first run that `attn automation runs` lists, and the run that the drawer shows as the last run, may not be the newest.
- attn refuses `launch.executable` in a Codex automation definition. Set `codex_terminal_executable` instead, and make any stand-in pass `app-server` on to the mock agent.
- Reverting an automation that was just made removes it.

## By hand

- **A missed time:** create one hourly schedule with `catch_up: latest` and another with `catch_up: skip`. Stop the daemon before the hour, then start the daemon again more than five minutes after the hour. The first automation starts one run, even when several scheduled times were missed, and the second starts none until the next hour.
- **A review request on GitHub:** ask first, because this check reaches GitHub. The check needs a signed-in `gh` and a small repository that no local folder holds. Create a review automation, refresh once, and have someone request your review. The first run clones the repository, and its agent starts in a worktree at the pull request's head. A draft pull request starts nothing.
