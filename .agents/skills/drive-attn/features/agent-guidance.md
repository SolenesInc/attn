# Agent guidance

What attn tells the agents it runs: session launch instructions, the attn map,
and bundled capability references. Every session starts with behavioral guidance
and a map naming commands and references (`attn skill --reference <name>`),
while people and maintainers can inspect the exact output with `attn skill` and
`attn prompts`. Feature-specific prompt text lives with its feature:
[garden.md](garden.md), [asks.md](asks.md), [vents.md](vents.md),
[crew.md](crew.md), [delegation.md](delegation.md),
[shared-codex.md](shared-codex.md), and [markdown.md](markdown.md).

## Sub-features

- `launch-instructions`: behavioral rules, delegation boundary, attn map, garden, and enabled feature guidance delivered at launch (or chief guidance for the chief).
- `attn-map`: capability overview printed at launch, by `attn skill`, and by `attn --help`, generated from the same catalog `map:` rows as the MCP server's instructions. A launch adds a feature's rows while its setting is on.
- `references`: bundled per-capability guides printed on demand by `attn skill --reference <name>`.
- `wrap-up`: guidance (`attn skill --reference wrap-up`) for handing over context, settling work, raising open decisions via `attn ask`, and self-closing while live delegates keep running.
- `retired-skill-pointer`: replace earlier versions' installed `attn` skill folders with a pointer to `attn --help` and `attn skill --reference`, leaving customized folders untouched.
- `prompt-catalog`: list, show, render, and explain every composed prompt offline with `attn prompts`.
- `presence`: report whether a shell runs inside attn and under which session with `attn presence`.
- `plugin-instructions`: deliver the same launch instructions to plugin harnesses whose adapter requests them.

## How to get to it

### People

- Nothing in the app shows what agents are told; settings that alter guidance belong to their respective features (asks, usage analytics, attn-workflow skill).
- Their own shell: `attn skill` and `attn prompts` below (neither requires a running daemon).

### Agents

- `attn skill` (`internal/catalog/content/skill.yaml`, `rust/attn-asks/src/reading.rs`; MCP tool `skill`, works without a daemon or session): bare prints the attn map, `--list` names all references, `--reference <name>` prints that reference (including `wrap-up` and `converse-and-observe`, which notes `attn agent close --self -m "reason"`).
- `attn prompts` (`rust/attnd/commands/src/prompts.rs`): `list`, `show <recipient>`, `render <recipient> <event>`, and `explain <recipient> <event>` (`--set name=value`, `--json`).
- `attn presence` (`cli/attn/src/commands/presence/mod.rs`; MCP tool `presence`, `internal/catalog/content/presence.yaml`, `rust/attnd/conversations/src/commands_session.rs`).
- `attn --help` and per-verb `--help`: authoritative CLI syntax.
- Launch prompt files (`internal/prompts/session.go`, `internal/prompts/content/`; the first folder of each path names who the text is for: `agents/`, `bots/`, `bot-chats/`, `bot-routines/`, `bot-workers/`, `everyone/` or `crew/`):
  - Crew priming and `crew/quick-capture.md`.
  - Attn map: `agents/session/attn-map.md` with `everyone/session/attn-map/{cli,skill}.md` and the rows (`map:` in `internal/catalog/content/*.yaml`, generated into `internal/prompts/hints_generated.go`), or `everyone/session/attn-map/tools.md` when attn's tools are present. A launch without the tools lists a row whose map names a setting only while that setting is on, and the ask and vent rows only when the session launched with asks or vents. It leaves out the ask lead, because the launch has its own section on asks. `attn skill` and `attn --help` list the leads and rows that no setting gates.
  - Behavior: `agents/agent-cli.md`, `everyone/agent-reach.md` and, except for a bot, `agents/session/rename-session.md` (or `agents/agent-tools.md`), `everyone/claude-code-peer-tools.md` (Claude Code), and, except for a bot's worker, `agents/agent-trust.md` and `agents/delegation-boundary.md` (`cli.md` or `tools.md`). A worker's own rules are in its opening ([bots.md](bots.md)).
  - Garden: `agents/garden.md` (`everyone/garden/{ids,guide,search,planting}-{cli,tools}.md`, plus `agents/garden-cli.md` when attn's tools are absent), and `everyone/garden/beds.md` when the profile has beds.
  - Feature blocks: `agents/ask/{rules,visuals}.md` (included when asks are enabled, except for a bot's own chat and a bot's worker), and CLI-only blocks omitted when attn's tools are present: `agents/session/queue.md`, `agents/ask/{cli,example}.md`, `agents/session/vent-guidance.md` (`vent-tools.md` / `vent-attn-only.md`, `vent-rules.md`), and `agents/session/pull-request-guidance.md`.
  - Bundled references: `internal/prompts/content/{agents,everyone}/references/`.

### Triggers

- Every launch composes launch instructions and delivers them via the harness's channel: appended system instructions for Claude Code (`rust/attn-adapters/src/claude/cli.rs`), developer instructions for Codex (`rust/attn-adapters/src/codex/shared.rs`), and the adapter for opting-in plugins (`rust/attn-adapters/src/plugin.rs`).
- At startup and when a harness executable setting is saved, the daemon replaces retired `attn` skills in `~/.claude/skills/attn` and `~/.agents/skills/attn` with the pointer (`internal/prompts/content/skills/attn/SKILL.md`) and syncs the enabled workflow skill (`rust/attn-transcript/src/attnskill.rs`). Named instances other than `dev` skip this unless `ATTN_AUTOMATION=1`, `ATTN_HARNESS_SKILL_SYNC=1`, and `ATTN_TOOL_HOME` are set.

## Driving it

Preconditions:

- Use the baseline instance with the daemon only.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-agent-guidance.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Make an agent folder with `A=$(mktemp -d /tmp/drive-attn-guidance-agent.XXXX) && echo "export A=$A" >> $DRIVE_ENV`, and save this fixture as `$A/.attn-mock-agent.json`:

```json
{"version": 1, "turns": [
  {"includes": "presence", "actions": [{"type": "attn", "args": ["presence"]}]},
  {"includes": "references", "actions": [{"type": "attn", "args": ["skill", "--list"]}]}
]}
```

`<terminal>` below is the agent's terminal id from `wsctl list`.

- **Read the map and references.** Run `./attn skill | head -1`: it prints `## What attn can do`. `./attn --help` prints the same map. `./attn skill --list` prints `artifacts`, `ask`, `browser`, `callouts`, `charter`, `code-navigation`, `converse-and-observe`, `delegated-agent`, `delegation-roles`, `delegation`, `delivery`, `garden`, `markdown`, `notebook`, `onboarding`, `review`, `showing`, `terminal` and `wrap-up`, one per line. `./attn skill --reference garden` prints the garden reference. `./attn skill --reference nope` exits 1 with `skill: no bundled reference "nope"; bundled references:` and the list.
- **Wrap up with real harnesses.** This checks model judgment, so the baseline mock cannot prove it.
  - On a named instance set `ATTN_AUTOMATION=1`, `ATTN_HARNESS_SKILL_SYNC=1` and `ATTN_TOOL_HOME` to an isolated home, with Claude and Codex configured to keep their transcripts in that home.
  - Use authorized authentication and real harness executables.
  - For each harness, ask a fresh session "close yourself" and read the self-close in its transcript and closed ledger row.
  - Give another session a seed whose outcome it can finish, wait for its completion report, then say "wrap up": the seed becomes harvested and the session closes.
  - Give a third session an unresolved decision, then ask "can I close you?": it opens an `attn ask` and stays open. Answer the ask and check that the agent acts on the answer and closes without another wrap-up request.
  - Keep the exact inputs, transcript excerpts, seed reads, open ask and ledger rows as proof.
- **Read the catalog.** Run `./attn prompts list`. It prints each recipient and its events, starting with `session: Working session: launch instructions and later notifications.` and `  launch -> launch_instructions`. `./attn prompts show session` prints every event's branches with their source files and the inputs each takes, such as `garden_available (flag)`, and `./attn prompts show session --json` prints the same as JSON. `./attn --help` lists every verb an agent can run, `skill` and `prompts` among them.
- **Explain a launch.**
  - Run `./attn prompts explain session launch --set garden_available=true --set asks_enabled=true`. It prints `session / launch -> launch_instructions`, then `Scenario preview of attn-supplied content, not evidence of delivery.`, then one line per block. Each block line is indented by depth, marked `[included]` or `[skipped]`, and names the block's id and source, such as `[included] session.agent-cli <- internal/prompts/content/agents/agent-cli.md (agent_tools = false)` and `[included] ask.rules <- internal/prompts/content/agents/ask/rules.md (asks_enabled = true)`. It also prints `Rendered content:`, which starts with `## What attn can do`. With `--set agent_tools=true` added, the `choose` blocks include the `-tools` blocks, such as `[included] session.agent-tools <- internal/prompts/content/agents/agent-tools.md (agent_tools = true)`, and skip their `-cli` siblings.
  - `./attn prompts render session launch --set garden_available=true` starts with `## What attn can do`. Its `## Working with attn` section has `Other agents, inside or outside attn, are your colleagues, not the user`.
  - `./attn prompts explain session nope` exits 2.
- **The agent receives its guidance.** Run `wsctl add-session --cwd $A --agent claude --label guidance-agent --id guidance-agent` and re-run `ls $A/.attn-mock-agent/` until it lists a `.jsonl` file, with a deadline that fails the run: the mock agent records its launch arguments there. `grep -c -- "--append-system-prompt" $A/.attn-mock-agent/*.jsonl` prints 1, and so do `grep -c "are your colleagues, not the user"` and `grep -c "Track committed work that outlives this turn in seeds"` on the same file. A Codex session receives them on its app-server conversation, not in its launch arguments.
- **Presence, both sides.** From the instance shell, `./attn presence` prints `not running inside attn` and exits 1. Run `wsctl input --id <terminal> --text "presence" --enter`: `./attn agent peek guidance-agent` shows `running inside attn (session guidance-agent)`.
- **The agent reads the reference list.** Run `wsctl input --id <terminal> --text "references" --enter`. Peek shows the same reference names as `./attn skill --list`.
- **The skill sync is skipped here.** Read the startup log with `./attn debug daemon-log --grep "skipping the retired"`. It prints `skipping the retired attn skill's pointer for instance "<name>"`.
- **Proof.** In `$P`, keep the output and exit code of each `./attn` command, a copy of the agent's `.jsonl` launch record, `./attn agent peek guidance-agent` after each prompt, and the daemon log line. Name each file for its way in, such as `agent-presence-peek.txt`.

## Contexts

- **Durability across restarts**: Claude Code receives current launch instructions on every start or resume; a resumed Codex conversation or chat reads them after its next compaction. References always come from the running binary.
- **Linux**: `attn skill`, `attn prompts`, and `attn presence` work the same on Linux.
- **Harnesses**: Claude Code receives appended system instructions, Codex receives developer instructions, and plugin harnesses receive instructions only when their adapter declares `launch_instructions`. Sessions attn did not launch have no attn map. Claude Code keeps its own tools, with launch instructions noting that `ListAgents` and `SendMessage` are not attn's (`attn agent msg` handles peer messaging, [inbox.md](inbox.md)).
- **Compatibility across versions**: sessions started by an earlier build keep the text they launched with, as the line above says. A Codex terminal conversation that holds no row of attn's intent map gets the map once, before its next prompt. `attn skill` prints the copy bundled with the running daemon (or local `attnd` when no daemon runs).

## Tests

- Stack: `cmd/attnd/presence_stack_test.go`.
- Editor: `cmd/prompt-editor/test/sheet.mjs` (`make test-prompt-editor`).
- Kernel: `native/crates/attn-app/tests/prompts.rs`, `internal/prompts/*_test.go`, `cmd/prompt-editor/*_test.go`.

## Gotchas

- Prompts and references are embedded at build time. After editing `internal/prompts/content/**`, run `make build` before `./attn prompts` shows the change, restart the instance's daemon before `./attn skill` does, and relaunch the agent before it reads the change.
- The prompt editor (`go run ./cmd/prompt-editor`, `cmd/prompt-editor/main.go`, with `docs/internal/prompt-authoring.md`) is how maintainers change the text. It is not a way in for people or agents, so nothing here drives it. Its tests are under Kernel and Stack.
- `attn prompts` is a preview: it says so, and it is not proof that an agent received the text. The proof is the mock agent's launch record.
- An input left out of `--set` is false or absent. `render session launch` without `--set garden_available=true` drops the garden guidance that every real launch carries, without `--set shell_hints=<text>` it drops the attn map's rows, and without `--set claude_code_peer_tools=true` it drops the line on Claude Code's own tools that every Claude Code launch carries.
- A named instance does not touch skills in your harness homes. Only production and `dev` do, and so does an instance whose shell sets `ATTN_AUTOMATION=1`, `ATTN_HARNESS_SKILL_SYNC=1` and `ATTN_TOOL_HOME`.
- The baseline cannot drive a plugin harness's launch instructions: the mock agent stands in only for `claude` and `codex`.
- `./attn presence` in the instance shell says `not running inside attn` because the launch unsets `ATTN_INSIDE_APP`. That is the right answer for that shell.
- Working but wrong: `attn session instructions` does not print what attn told a session. It asks a model about another session's conversation ([ledger.md](ledger.md)), though its name reads like the launch instructions this file describes.
