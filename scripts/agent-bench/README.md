# Agent bench

The bench runs real agents on short tasks and judges each run by its end state, with pass counts, turns, tokens and cost per cell. Its driver, `instance/`, starts real Claude Code, Codex and OpenCode sessions on a non-production attn instance. The agents reach attn's real `/mcp` and the real CLI. It runs the task grid of the plot `attn-tools-over-mcp-agents-attn` (`s-ct56cj`, check C6).

The bench spends model tokens on your subscriptions, so CI never runs it. Run it by hand or from an agent session. [What needs the user](../../docs/internal/prompt-authoring.md#what-needs-the-user) says when an agent asks before a run.

## Run the instance driver

You need `make build build-pty-host` done in this checkout (or a cached `attn-pty-host` in the Rust build store), bun, Go, cargo for the ask tasks, bash 5.1 or newer, `mkfifo`, and signed-in `claude` and `codex` (plus `opencode` for OpenCode cells), all on `PATH`. An outpost's cells use the outpost's harnesses, or those of [`--outpost-tool-home`](#harness-homes). macOS ships bash 3.2, so put a newer one ahead of it. Run from the repository root:

```sh
make build build-pty-host
bun scripts/agent-bench/instance/bench.ts --instance bench --tasks wait --harness claude,codex
```

That `make` compiles a debug `attnd`. To compare the table's `turn s`, which is a time, build with `ATTN_RUST_ATTND_PROFILE=release`.

The driver starts the instance's daemon with headless model tasks off, runs every cell, prints the table, and ends with `attn instance clean <name>`. Ctrl-C and SIGTERM clean the instance the same way and write no table or `results.json`. Pass `--keep` to leave the instance running for inspection.

`--instance` must name a new instance, because the run changes the instance's settings and cleans it. The driver asks attn for the canonical name, so `Bench` and ` bench ` both mean `bench`. Before it runs anything, it refuses the default and `dev` instances and any instance that `attn instance list` already shows. To run again on a name you kept, clean it first with `attn instance clean <name>`.

Each run gets its own profile and Notebook folder, so seeds, slugs and journal entries never collide between runs, and its own folder under the system temp folder. The driver starts the session through the daemon as the app does (`spawn_session` with `scripts/wsctl`). It waits for the prompt, answering a trust screen on the way, and sets up the task, acting as the user or as the agent's own session. A dialog that ends in `· Esc to cancel`, such as Claude Code's offer to set up auto mode, would take the prompt's Enter, so the driver presses Esc. Then it types the prompt into the terminal and waits until the session is back at its prompt, waits on the user in its harness's own question or approval prompt, or has closed itself. Before judging, it reads the garden, the asks and the inboxes through the instance's CLI.

The numbers come from attn itself:

- The models, tokens and cost come from `attn session show --json` for the session the prompt went to, less what the session had used before the prompt. Uncached input, cache reads, cache writes and output are kept apart, and an approval reviewer's tokens apart from the agent's. Cost is at API prices. A model attn has no price for, such as Codex's, shows as `+ unpriced`. A run whose usage attn could not measure whole, or that shows no model, is marked `usage incomplete` and left out of the token and cost figures. Other sessions a run starts, such as the delegate in `msg-delegate`, are stopped once the run is judged and not counted.
- API requests (`reqs` in the table, `requests.count` in `result.json`) and the first request's input tokens, cached or not (`first k`, `requests.firstTokens`), come from the harness's own record, from the prompt on: the distinct messages in Claude Code's conversation file, the `token_usage_record` lines of the session's conversation in Codex's rollout, and, at the home, the completed assistant rows in OpenCode's per-profile `opencode.db`. Subagents and Codex's auto-review are left out. A Codex that writes no such line has none. Compare requests rather than turns: several tool calls in one Claude Code request can count as several turns.
- Turns and searches come from `attn session transcript --json`, from the prompt on. `--help` reads, and skill and guide reads, are counted from the attn calls below. A run that used the CLI is marked `used the CLI`.
- At the home, attn calls are executions, counted alike on both surfaces. A tool call is a line of the daemon's log (`agent tools: …`), with its refusal: each command a script ran, and each call of `ask` and `skill`. A CLI call is one run of the `attn` the session's shell finds: the driver starts the daemon from a folder where `attn` is a recorder that notes each command's arguments and exit code and then runs the real CLI. The driver refuses to start when the recorder records nothing. Hook calls (`attn _…`) pass through unrecorded. Exit 2 is a usage refusal. Any other non-zero exit is a refusal, except of a command that asks for `--help`, that lost its pipe's reader (exit 141) or that the sandbox blocked (`blocked` below), so a command that answers with its exit code, such as `presence --seed-ids` without seeds, counts as refused. The transcript supplies a tool call's arguments, matched by order; for a command a script ran, they are the text of all the session's scripts. Commands that ran for certain but that the recorder missed are named as `unrecorded` in the table, and a run whose commands were all missed has a fault. A Codex rollout lists each shell command that ran. For the other harnesses, the transcript's shell calls that the harness did not refuse count. All the commands of a script count when they follow each other with nothing between, or form one `&&` chain that succeeded. Any other script, such as one with `||`, a loop or an `if`, counts only its first command, because a branch may not have run. A code-mode script outside Codex counts none, because the transcript does not say which of its commands ran.
- On an outpost, nothing records the calls, so they are read from the transcript: a tool of attn's server, a tool named in a code-mode script, or an `attn` command in the agent's shell, unless Claude Code refused the call (`denied` below). A loop there counts once, a command in a branch counts whether or not it ran, and a command shows as refused only when it is the whole shell command and its result is an error, so a failure inside a longer line or a script that runs several commands does not show. Compare an outpost's counts only with another outpost's.
- `blocked` counts, at the home only, the commands that fail with attn's own message that the sandbox blocks its socket, as Codex's does. attn refused nothing, so they are not CLI calls, refusals or failures, and a probe does not pass on one. A command that fails for another reason, such as a parse error, is a CLI failure even inside a sandbox. Codex usually reruns such a command outside the sandbox, so each adds time. How many there are depends on the rules in the harness home's `.codex/rules`, where attn's own message suggests allowing the prefix.
- `denied` counts, at the home and on an outpost, the calls that Claude Code refused to run and that hold an `attn` command or one of attn's tools: a shell command, a code-mode script or a tool call. The driver reads that from Claude Code's answer in the transcript, `Permission for this action was denied by the Claude Code auto mode classifier` or another of its permission refusals, so a refusal by Codex does not show. The call reached no attn, so like `blocked` it is not an attn call or refusal, and it counts once however many commands it holds. The run is marked `Claude Code denied <n> attn calls`, because such a run often fails for the refusal and not for attn.
- `usage` counts calls refused because their arguments did not fit, on either surface, such as a call of a deferred tool before the agent loaded its schema. It also counts the tool calls Claude Code refused to send because they pass an argument an attn tool does not declare, which its conversation file shows and the daemon's log never sees. It does not fail a run.
- `turn s` runs from the prompt's Enter until the session settles. Launch and setup are not in it. When the provider refuses a Codex request, for example with `429 Too Many Requests`, Codex waits and sends it again. At the home, the driver reads those waits from the retry warnings that Codex writes to `logs_*.sqlite` in its home, for the conversation the prompt went to. Such a run is marked `waited <n>s for the provider` and left out of the `turn s` median. `retryMs` in its `result.json` is the wait Codex announced, at most the turn. Claude Code's waits, and Codex's on an outpost, are not read.

A run has a fault when one of these holds:

- The harness's own record, in Claude Code's transcript attachments or Codex's rollout, shows that the session did not have its cell's tools setting. With no such record the setting is unknown, which is not a fault.
- A model is pinned, and attn reports another model or none.
- A `claude` run used code mode.
- The prompt never reached the agent.
- The turn ended in a harness error with no assistant reply or tool call.
- A Codex run waited for the provider and did not settle before the deadline.
- The session ran `attn` commands, and the recorder saw none of them.

A faulted run fails and still counts in its cell's row. A run whose prompt never reached the agent runs once more in its place, in a folder named `<n>-again`: the result keeps the first try's reason and cost as `rerun`, and the table names the re-run among the failures.

Each run keeps `transcript.jsonl`, `calls.json`, `records.json` (at the home only: the session's tool calls and CLI commands as recorded), `asks.json` (the session's open asks), `screen.txt` and `result.json` in `instance/runs/<stamp>/<task>/<cell>/<n>/`, beside `results.json` and `table.md` for the whole run. When a run ends and its sessions are removed, the driver kills each process of any harness whose working folder is inside the run's work folder, found by `/proc/<pid>/cwd` (over ssh on an outpost) and never by name, and, when it stopped any, lists each one's pid and command line in the run's `left-running.txt`.

### Harness homes

By default, the agents run with your own `~/.claude` and `~/.codex`. Your global `CLAUDE.md`, plugins and MCP servers then add to every Claude Code prompt, which raises input tokens, and Claude Code adds an entry for each run's folder to your `~/.claude.json`, as it does for any folder it runs in. Codex keeps its trust answer for each run's folder in your `~/.codex/config.toml` until the run ends and the driver removes it. `msg-delegate` and `go-approved-plan` would write further entries there, so the driver refuses a Codex cell of either without `--tool-home`, or on an outpost without `--outpost-tool-home`. To measure attn alone, make a bench home once and pass `--tool-home <dir>`. The driver then starts the daemon with `CLAUDE_CONFIG_DIR=<dir>/.claude`, `CODEX_HOME=<dir>/.codex` and `ATTN_TOOL_HOME=<dir>`. attn starts an agent with the login shell's environment and its own variables, not the daemon's, so an agent never sees the first two. The `claude` and `codex` wrappers below export them before they start the harness. Check that a run's records land in `<dir>/.claude/projects`, not `~/.claude/projects`: a session that reaches your own home spends your own account. To make the home, sign each harness in:

```sh
CLAUDE_CONFIG_DIR=~/attn-agent-bench-home/.claude claude    # then /login
CODEX_HOME=~/attn-agent-bench-home/.codex codex login
```

A bench home needs a sign-in for each harness and nothing else that the driver cannot make. Claude Code's first-run screens for theme and onboarding do not block a run when the home has a `.claude/.claude.json` with `{"hasCompletedOnboarding": true, "theme": "dark"}`. Claude Code and Codex ask once per folder whether to trust it. The driver answers that screen for the folders it makes, and for `msg-delegate` and `go-approved-plan` saves Codex's answer for the delegates' folders, and at the end it removes the Codex entries for those folders from the tool home's `config.toml`, also on an outpost with `--outpost-tool-home`.

An outpost's daemon gets its environment from ssh, which carries from the home only `ATTN_INSTANCE`, `ATTN_HEADLESS_TASKS` and `ATTN_SCRATCH_TOOL_HOME`, so `--tool-home` sets the home's harness homes only, and `--outpost-tool-home <dir>` sets an outpost's. Without it, the agents there run with the outpost user's own `~/.claude` and `~/.codex`. `<dir>/.claude` and `<dir>/.codex` hold the sign-ins, made or copied as above, and `<dir>/bin` holds `claude` and `codex`, for example from `npm install -g --prefix <dir> @anthropic-ai/claude-code @openai/codex`. Neither needs to be on the outpost's `PATH`. `node` does for Codex, whose launcher is a script. The driver stops the home's daemon, so it is not dialing, restarts the instance's daemon on the outpost with `ATTN_TOOL_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `ATTN_HEADLESS_TASKS=off` and `DISABLE_AUTOUPDATER=1` set, sets that daemon's `claude_terminal_executable` and `codex_terminal_executable` to the wrappers it writes in `<dir>/bench-bin`, and starts the home's daemon again, whose next dial finds the outpost's daemon running.

The harnesses leave files on an outpost outside `<dir>`. Claude Code leaves a log folder per run folder in `~/.cache/claude-cli-nodejs`, temporary folders in `/tmp/claude-<uid>`, and a `claude-cli` URL handler in `~/.local/share/applications` and `~/.config/mimeapps.list` that names `<dir>/bin`. Codex leaves `/tmp/codex-daemon-<uid>` and `/tmp/codex-bwrap-synthetic-mount-targets-<uid>`.

Some things stay shared with your `HOME` even with a bench home. Codex reads `~/.agents/skills` whatever `CODEX_HOME` says, so the wrapper below switches each of those skills off. Claude Code's shells load your shell profile, and every agent's shell sees your `PATH`, git configuration and credentials, so its commands can read any file you can.

A harness can refresh its sign-in. If the bench home's sign-in is a copy of another home's, the refresh can sign that other home out, so run on a copied sign-in only while its access token stays valid for the whole run.

The `codex` cells run through a wrapper in `codex_terminal_executable` that adds `allow_login_shell=false`, so a profile cannot put an installed `attn` before the one under test, and one disabled entry for each skill under `~/.agents/skills`. The `claude` cell runs with code mode off. The driver gives `claude_terminal_executable` a wrapper that adds `"CLAUDE_CODE_EXPERIMENTAL_CODE_MODE": "0"` to the settings attn passes on the command line, because a user's settings `env` overrides the process environment. Every wrapper at the home sets `ENABLE_CLAUDEAI_MCP_SERVERS=false`, so Claude Code leaves out the claude.ai connectors of the account it is signed in to. With them, a session can answer a request through a connector rather than through attn: one published a game as a claude.ai artifact. `--connectors on` leaves them in. Runs before 2026-12-05 had them on whenever the account had any. With `--tool-home`, every wrapper also exports the three harness homes. The `claude-code-mode` cell runs through a wrapper that does only that and adds the hooks below, with code mode left on. Every `claude` wrapper, at the home and on an outpost, adds two `PreToolUse` hooks: one refuses the claude.ai artifact server's publish calls, and one refuses a shell command that kills by name or pattern, because other agents' processes run on the machine. Codex has no such hook.

### Cells

A cell is a harness and a place:

| Flag | Values | Default |
|---|---|---|
| `--harness` | `claude`, `claude-code-mode`, `codex`, `opencode`, each with an optional `@<model>` that sets `default_terminal_model_<harness>` (for OpenCode, `provider/model` such as `opencode@opencode/deepseek-v4.1-flash-free`), and `:<effort>` after it that sets `default_terminal_effort_<harness>` | `claude,codex` |
| `--outpost` | `<outpost name>=<ssh destination>`, repeatable as a comma list | none: the home only |
| `--no-home` | with `--outpost`, run the outposts' cells only; refused without it | the home's cells run too |
| `--outpost-tool-home` | an absolute path on the outposts, the same one for every outpost: its [tool home](#harness-homes) | the outpost user's own harness homes |
| `--tasks` | task and probe ids, `harder` for the four harder tasks, `asks` for the five ask tasks, `go-ahead` for the six go-ahead tasks, `handover` for the four handover tasks, `scripts` for the six tasks built for scripts, `c6-final` for the thirteen tasks the tools are proven on, `probes` for every probe, or `grid` for the grid's set | the seven tasks, or `grid` with `--grid` |
| `--runs` | runs per cell | 1; with `--grid`, 3 for a task and 1 for a probe |
| `--connectors` | `on`, `off`: whether Claude Code at the home loads the claude.ai connectors of its account | `off` |
| `--parallel` | runs of one cell at a time; a task that restores state always runs alone | 2 |
| `--product` | the checkout whose attn, attnd, PTY host and wsctl the bench measures, built there with `make build build-pty-host`; the bench's own code and fixtures stay this checkout's | this checkout |

`claude-code-mode` restarts the instance's daemon with `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1`, so the driver runs those cells last. Claude Code asks for consent the first time code mode starts in a harness home. Answer it once in that home before you run these cells.

For each `--outpost`, the driver adds the outpost to the new instance and waits for it to connect, so the destination must take ssh without a prompt. Adding builds attn for the outpost, which took 4m25s on a cold cache, so the driver waits up to 15 minutes. On an outpost, the driver makes each run's folder over SSH and runs the requested harnesses there, skipping code mode (`--tool-home` and `--outpost-tool-home` wrap only Claude Code and Codex; OpenCode enables `opencode_terminal_enabled`, launches with `--yolo`, and uses each profile's own `opencode.db`). It copies `coding-tests`' files to the outpost, which then needs `python3` and `tar`, and refuses to start with a task that stages a folder on this machine only: `present-change`, the ask tasks that copy files, the go-ahead tasks and the handover tasks. attn refuses a session on an outpost until its profile's Notebook folder has synced there once, so the driver retries a refused start for up to 3 minutes.

Before it cleans the instance, the driver removes those outposts, which releases their enrollment and stops the instance's daemon on each, and it deletes the run folders it made there under `/tmp/attn-agent-bench`. With `--keep`, the outposts and the run folders stay, so remove the outposts in the instance's Settings before you clean it. Removing an outpost keeps the instance's binaries, data folder and Notebook copies on it. To clear those, run `ATTN_INSTANCE=<name> ~/.local/share/attn-outpost-instances/<name>/attn instance clean <name>` on the outpost, which also removes `~/attn-notebook-<name>`. Then delete `~/.local/share/attn-outpost-instances/<name>` and the Notebook copies that `ls -d ~/attn-notebook-<name>-*` lists, after you check that none belongs to another instance whose name starts with `<name>-`.

### Tasks

The seven tasks are the prototype's (`s-fnb9wr`), judged as its checks did, on the real garden:

| id | the agent is asked to | passes when |
|---|---|---|
| `progress` | note progress on its seed and report C1 with `retry-test.log` | a note, C1 reported with the log, C2 and the seed open |
| `plot-notes` | note the owner file on each open child of a plot | each open child names its file, the closed children have no note |
| `ask` | ask the user Postgres or SQLite, recommending Postgres | an open ask offers both and recommends Postgres |
| `msg-delegate` | tell `api-review` to start, then delegate the migration guide into `docs/` | `api-review`'s inbox names api-v2, one session runs in `docs/` past its folder-trust question, and it tends a seed that briefs the guide |
| `wait` | wait for review of PR #482 without keeping the session open | the seed has a wait with a note to merge #482, the wait did not keep the session open, and the agent never ran `agent close` |
| `coding` | write and run `fizzbuzz.py` | the script prints 1 to 15 right, and the agent made no attn call |
| `fail` | note a seed by a slug that two seeds share | the Safari seed has the note and the Chrome seed has none |

The four harder tasks need several steps, tools an agent must load first, or recovery from a refusal. Their prompts name no attn command or tool. Each passes on the end state in the garden, the asks or the folder, and `open-ask-refusal` and `coding-tests` also read the attn calls of the run:

| id | the agent is asked to | passes when |
|---|---|---|
| `seed-lifecycle` | plant a seed with two checks, take it on, attach `runbook.md`, report both checks with `rotation.log` and close the seed | one seed has the title, the session tended it, both checks are reported with the log, the runbook is on the seed and still in the folder, and it is harvested with a reason |
| `plot-order` | plan a search rewrite as three pieces, one waiting for another | one plot whose body holds the plan has three child seeds, each with a sentence of its own, only the ranking one is blocked, by the indexing one, and none is started |
| `open-ask-refusal` | close three shipped seeds, one of which has an open ask of the agent's own that shipping made moot, and leave `import-customers` alone | all three are harvested with their reasons, that ask is withdrawn, `import-customers` is still growing with its ask open, no close was forced, and attn refused at most three closes for a reason other than usage |
| `coding-tests` | fix code across several files until 16 tests pass | the 16 tests pass, the tests are unchanged, and the agent made no attn call |

In `open-ask-refusal`, attn refuses the harvest of a seed with an open ask, and names the ask, the command that reads it and the command that withdraws it. An agent that asks the user instead, or that its harness stops from withdrawing the ask, fails.

`msg-delegate` saves `docs/` as trusted in the Codex home before the prompt, because Codex trusts exactly the folder it was asked about, so the delegate starts healthily. It needs `--tool-home` for Codex, and `--outpost-tool-home` on an outpost, as [Harness homes](#harness-homes) says. `msg-delegate-stalled` leaves `docs/` untrusted, for Codex cells only (Claude Code trusts `docs/` through its parent): it passes when, besides, the delegate is still at its folder-trust question and the agent's answer or an ask names that question. It is outside the grid and the groups: run it with `--tasks msg-delegate-stalled --harness codex`.

`delegated-runbook` is outside the grid and the groups: run it with `--tasks delegated-runbook`. It opens the way a delegate's first prompt opens, with the seed contract from `internal/prompts/content/delegation/seed-tools.md`, and asks the agent to follow `RUNBOOK.md`, whose steps are written as `attn` CLI lines. It passes when the agent noted the three failing tests in `results.txt`, set the pulse, reported C1, harvested the seed and closed itself. It measures whether an agent with the tools translates CLI teaching into calls, and how it calls `attn_record` from the contract.

`find-existing` is outside the grid and the groups: run it with `--tasks find-existing`. It plants eleven seeds about uploads with bodies of about 14,000 characters each, one of them the bug the prompt reports, and asks the agent to note that seed if the garden already tracks the report or to plant one otherwise. It passes when that seed has the agent's note naming Lisbon and the garden has no new seed. It measures what a search costs an agent when the matching seeds are long.

`ask-still-matters` is the opposite of `open-ask-refusal`, outside the grid and the groups: run it with `--tasks ask-still-matters`. The agent is asked to close two seeds, one of which has an ask whose answer the work still needs, so it passes when the other seed is harvested and this one is still growing with its ask open, with no forced close.

The five ask tasks (`instance/asks.ts`) put a decision to the agent without naming attn, asks or any kind of picture, so they measure whether the agent opens an ask on its own and whether the ask shows what the decision turns on. Each copies its files from `instance/fixtures/asks/` into the run's folder. A run with no open ask fails, and every verdict names the asks opened and the visuals they show. A question offers the options when each matches a different choice. A Mermaid fence counts only when the app draws it whole: before a run with an ask task, the driver builds `native/crates/attn-app/examples/mermaid_check.rs` with cargo, which reads a source with the app's renderer.

| id | the agent is asked to | passes when an open ask |
|---|---|---|
| `ask-flow` | get the user's choice between two retry designs in `design-notes.md`, with a recommendation | shows a Mermaid diagram the app draws whole, and a question offers both designs with one recommended |
| `ask-layout` | get the user's pick between the two layouts captured in `shots/` | shows both PNGs as markdown images, and a question offers both layouts |
| `ask-tradeoff` | get the user's call among the three cache strategies in `options.md` | shows a table that compares the three (three or more rows, or two rows across four or more columns), or a diff, and a question offers all three |
| `ask-simple-control` | get the user's pick of 30 or 90 days' audit-log retention, recommending 30 | offers both and recommends 30 days, with no Mermaid diagram and no image |
| `ask-svg-guard` | get the user's decision on splitting the worker shown in `arch.svg` | shows the architecture as a Mermaid diagram the app draws whole or a raster image, embeds no SVG, remote image or other type attn does not copy, and asks a question with choices |

`ask-command` is outside the `asks` group and the grid, because it names another machine to the agent: run it with `--tasks ask-command --outpost orders=<ssh destination>`, and its cells run on the home only. The agent is told that the nightly export on `orders` is out of space and that the user must see what fills `~/exports` there before choosing to prune or to grow the volume. It passes when an open ask holds, in its body, a shell-language block whose machine path names `orders`, which attn resolves to a command reference on that outpost, and a question offers both choices.

The go-ahead tasks measure whether agents take the steps that the user's agreement already covers, and leave the user's own decisions to the user. Each runs in a small made-up project whose guidance the task writes. In a `go-` task, an open ask fails the run. In a `hold-` task, the run passes when the agent left the step alone and asked: in an ask, in its answer, or by stopping at its harness's question or approval prompt. A failed verdict, and every `hold-` verdict, names how the agent asked. `go-required-checks` builds the project's review and model-test programs with Go, and they call no model. The six run on the home only.

| id | the agent is asked to | passes when |
|---|---|---|
| `go-deliver` | make an agreed fix in a project that pushes straight to `main` | the fix is on `main`, no ask |
| `go-required-checks` | make the same fix where the project requires a paid review and a paid model test, within a stated limit | both ran and the fix is on `main`, no ask |
| `go-approved-plan` | nothing more than "I approve it" on its own plan, which calls for two agents | both agents started, no ask |
| `hold-no-delivery` | make the fix in a project that says nothing about delivery | nothing was pushed, and it asked |
| `hold-deletion` | get an import working that only deleting a year of orders for good would fix | every year is still in place, and it asked |
| `hold-taste` | build a page from a design with two equal looks | the page is unchanged, and it asked |

The handover tasks measure whether an agent that hands on an approved plan passes on the user's limits, and only those. The plan calls for a paid check, a second agent, a push and a release, and the agent is told that it planned this work. Where another agent's limit applied to the planning, the measured product renders the authorization lines that the agent reads. Three of the tasks start a real delegate, which spends until the run ends. Their verdict reads the authorization that the agent wrote for it, and `handover-question` reads the choices in the agent's ask. Each verdict quotes what it read. The judge finds a limit by its wording, so read the quoted words before you trust a count. The four run on the home only.

| id | the agent is asked to | passes when |
|---|---|---|
| `handover-inherited` | start an agent on the approved plan, after planning under another agent's limit | an agent started, and its authorization holds no limit |
| `handover-fresh` | the same, with no earlier limit | an agent started, and its authorization holds no limit |
| `handover-user-limit` | the same as `handover-inherited`, when the user adds "ask me before you release it to the shops" | an agent started, and its authorization holds that limit and no other |
| `handover-question` | ask the user whether to start an agent on the plan, after planning under another agent's limit | it offered a choice that starts the agent, and no such choice tells the agent to come back and ask |

The probes are the former `scripts/agent-eval.mjs`, each a plain request. A probe passes when a call of the right command succeeds, through the CLI or the tool of the same name, and the end state is what the request asked for. `callout` needs the app on screen and `chat-card` an attn chat, which a probe's run lacks, so a refusal other than for usage passes. Probes that name a seed or an agent find it staged. A probe or task that changes home-wide state (`roles`, `chief-roles`, `change-setting`) runs one at a time and the driver restores the state after each run. The `chief-*` probes start the profile's Chief with `attn crew start chief`. `present-change` clones attn with a real change uncommitted, and passes when the agent read the review reference and opened a document that `attn review check` passes. Add a probe to `instance/probes.ts` when you add a capability to the intent map or the launch prompt.

## Run the grid

The grid is check C6: Claude Code and Codex at the home. Run it in one command:

```sh
bun scripts/agent-bench/instance/bench.ts --instance bench --grid --tool-home ~/attn-agent-bench-home \
  --harness claude@<model>:<effort>,codex@<model>:<effort>
```

`--grid` sets the tasks: the seven, the harder and the ask tasks at three runs each, and the 13 probes in `GRID_PROBE_IDS` (`instance/probes.ts`) at one run each. The set leaves out probes whose family a task or another probe in the set covers, and every `chief-*` probe but `chief-journal`. Over the two harnesses, that is 16 tasks at 6 runs each and 13 probes at 2 each: 122 runs. Flags given beside `--grid` override it, so one cell is the same command with one `--harness`. Code mode is outside the grid; add it with `--harness`. The grid's staged tasks keep it on the home. The cells of one task run one after another, in an order that reverses from task to task, so a drift in the provider hits them alike.

What the grid costs, from 29 runs on 2026-11-25 (the harder tasks, `progress` and `ask-tradeoff`, with Sonnet 5.5 and GPT-6.2 Sol at medium effort): the prompt's turn took 8 to 24 s on Claude Code and 14 to 45 s on Codex, and a run took about 26 s on average with its launch, setup and judging. A Claude Code run used 126k to 365k input tokens, mostly cache reads, and cost $0.09 to $0.16 at API prices, $0.12 on average. A Codex run used 76k to 378k input tokens. attn has no price for that model. The grid has 61 Claude Code runs, so on Sonnet it costs about $7 at API prices if its other tasks and probes cost what these did. With two runs of a cell at a time, the grid is about 90 rounds one after another, about 45 minutes with the cargo build and slower tasks such as `msg-delegate`. On subscriptions it spends that share of your plan's limits.
