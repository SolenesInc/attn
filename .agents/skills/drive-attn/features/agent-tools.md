# Agent tools

The agents attn runs call attn through five MCP tools instead of the `attn` CLI:
`attn_record` and `attn_do` run a JavaScript script, and `ask`, `tell` and `skill` are
the commands themselves. A script calls each `attn` command as a function (such
as `seed_note({seed, text})` for `attn seed note`) acting as the calling
session. Claude Code, Codex, and plugin harnesses each receive the tools in
their own way, and sessions on an outpost call that outpost's tools. Each
command's own behavior belongs to its feature's file, such as
[garden.md](garden.md) for seed commands.

## Sub-features

- `tools-claude`: Claude Code receives the five attn tools over HTTP MCP, auto-allowing `attn_record`, `skill`, `ask`, and `tell` while leaving `attn_do` to normal approval, scoped to the terminal's active session.
- `tools-pictures`: `surface_shot` and `tile_shot` return captured screenshots as image content on Claude Code and as file paths on Codex and plugin harnesses.
- `tools-script`: `attn_do` runs any attn script command, while `attn_record` runs only reads and records and refuses action commands (`module_run` runs there for a `read_only` command, and `tile_call` when its method has effect `read`), returning output plus a `changed:` summary.
- `tools-help`: `skill()` lists attn capabilities and `skill({command})` prints a command's or family's signature and rules, guiding agents away from retired per-command tool names.
- `tools-codex`: shared Codex conversations get attn's MCP tools automatically, auto-approving `attn_record`, `skill`, `ask`, and `tell` while routing `attn_do` through Codex approval and tracking conversation switches.
- `tools-plugin-driver`: a plugin adapter that declares `agent_tools` receives attn's MCP endpoint on spawn and resume ([harnesses.md](harnesses.md) `plugin-driver`).
- `tools-outposts`: a session on an outpost calls that outpost's own `/mcp`, which runs home commands at the home as that session ([outposts.md](outposts.md) `remote-tools`).
- `tools-chat`: chat sessions (`chat_agents_enabled`) on supported harnesses receive attn's HTTP MCP server and launch instructions scoped to that chat session.
- `tools-teaching`: agents learn the intent map (asks before surfaces, when `surfaces_enabled` is on) from the MCP server's instructions, and script rules and common command signatures from the tool descriptions. Claude Code gets the map in its launch instructions instead, and its subagents from `SubagentStart` hooks.
- `tools-texts`: prompts, inbox rings, delegation briefs, crew messages, and garden updates name commands as tool calls for sessions launched with attn's tools, and as CLI commands otherwise.
- `tools-call-log`: every tool call, script run, and MCP handshake writes an `agent tools:` line to the serving machine's daemon log with command, credential, session, and outcome.
- `tools-first-turn`: Claude Code's mod holds the first turn (and mail-resumed turns) until attn's MCP server connects so the opening brief already has attn's tools.

## How to get to it

### People

- Where people see what agents do: the call's result (such as a note in `attn seed show` authored by the session), the harness's own screen (Claude Code shows "Called attn"), and `agent tools:` lines in the daemon log ([diagnostics.md](diagnostics.md)). The app shows no call view of its own.

### Agents

- MCP tools: `attn_record`, `attn_do`, `ask`, `tell`, and `skill` (`skill()`, `skill({command})`), served over HTTP at `/mcp` on the daemon's port (`rust/attnd/agents/src/agent_tools.rs`, `rust/attn-network/src/mcpserver.rs`; named `mcp__attn__<tool>` in Claude Code). Script functions expose offered commands from `internal/catalog/content/*.yaml` as `<family>_<verb>` (`rust/attnd/agents/src/agent_script.rs`, `internal/script`).
- Harness launch wiring: Claude Code (`rust/attn-adapters/src/claude/cli.rs`), shared Codex (`rust/attn-adapters/src/codex/shared.rs`), plugin adapters (`rust/attn-adapters/src/plugin.rs`), and chats (`chat_agents_enabled`).
- Prompts & instructions: server intent map (`internal/catalog/content/server.yaml`), tool descriptions (`attn_record`, `attn_do`, `skill`), `-tools.md` notification texts (`internal/prompts/content/agents/delegation/seed-tools.md`, `seed-checks-tools.md`, `internal/prompts/content/session/garden-update-tools.md`, `garden-update-whole-tools.md`, `inbox-notification-tools.md`, `peer-reply-tools.md`, `tender-resume-tools.md`), and `skill()`'s map (`everyone/session/attn-map/{tools,tools-skill}.md` and the intent map's rows that no setting gates).
- CLI fallback: every command remains available as `attn <family> <verb>` for harnesses that do not receive MCP tools.

## Driving it

The mock agent never calls a tool, so these recipes run the real harnesses with short prompts. Each prompt spends tokens.

Preconditions:

- A daemon-only instance from the baseline, before `./attn daemon ensure`: run `write-env.sh <name>` and the mock GitHub as [../SKILL.md](../SKILL.md) says.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-agent-tools.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Give the real harnesses scratch homes under the tool home and trust their work folders. Claude Code signs in to the test account, as [Sign in to real accounts](../SKILL.md#sign-in-to-real-accounts) says: without `ATTN_TEST_ACCOUNTS`, `sign-in.sh` stops the recipe. The test accounts have no Codex provider, so Codex's home holds a copy of your own Codex sign-in. The daemon drops a `CLAUDE_CONFIG_DIR` or `CODEX_HOME` in the env file ([README.md](README.md)), so `ATTN_CLAUDE_EXECUTABLE` and `ATTN_CODEX_EXECUTABLE` name wrappers that export each harness's home and run the real binary:

```bash
. /tmp/drive-attn-<name>.env && T=$ATTN_TOOL_HOME && mkdir -p $T/.claude $T/.codex $T/bin $P/work/claude $P/work/codex && python3 -c 'import json,sys,os; w=sys.argv[2]; t={"hasTrustDialogAccepted":True,"hasCompletedProjectOnboarding":True}; json.dump({"hasCompletedOnboarding":True,"projects":{w:t,os.path.realpath(w):t}},open(sys.argv[1]+"/.claude.json","w"))' $T/.claude $P/work/claude && .agents/skills/drive-attn/scripts/sign-in.sh $T claude && cp ~/.codex/auth.json $T/.codex/ && printf '[projects."%s"]\ntrust_level = "trusted"\n' $P/work/codex > $T/.codex/config.toml
. /tmp/drive-attn-<name>.env && T=$ATTN_TOOL_HOME && printf '#!/bin/sh\nexport CODEX_HOME=%s/.codex\nexec %s "$@"\n' $T "$(which codex)" > $T/bin/codex && chmod +x $T/bin/codex && echo "export ATTN_CLAUDE_EXECUTABLE=$T/bin/claude ATTN_CODEX_EXECUTABLE=$T/bin/codex" >> $DRIVE_ENV
```

- The tool home holds the test account's Claude sign-in and the copy of your Codex sign-in. [Cleanup](../SKILL.md#cleanup) removes them with the tool home. On macOS, this Claude Code also reads your own Keychain sign-in.
- Then, in a new command, start the daemon with `./attn daemon ensure`. Check its environment before the first launch: `tr '\0' '\n' < /proc/$(cat $(./attn instance resolve --field dataDir)/attn.pid)/environ | grep -E '^ATTN_(CLAUDE|CODEX)_EXECUTABLE='` (on macOS, `ps -E -ww -o command= -p <pid> | tr ' ' '\n' | grep -E '^ATTN_(CLAUDE|CODEX)_EXECUTABLE='`) prints both wrappers under `$ATTN_TOOL_HOME/bin`.
- Plant the seed the agents note on: `S=$(./attn seed plant "Agent tools drive" -m "Each harness notes here through the tools." --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])') && echo "export S=$S" >> $DRIVE_ENV`.
- Write one prompt per harness, each naming the seed written out: `printf 'Use the attn MCP tools, not the shell or the attn CLI. Read seed %s with attn_record, then note "%s through the attn tools" on it with attn_do. Reply with the note id and stop.\n' $S Claude > $P/prompt-claude.txt`, and the same with `Codex` into `$P/prompt-codex.txt`.
- "The call log" below is `./attn debug daemon-log --since 30m --grep 'agent tools:'`. Re-read it until the line you wait for appears, with a deadline of 3 minutes per call.

Steps:

- **Claude Code calls a tool.** Run `wsctl add-session --cwd $P/work/claude --agent claude --label tools-claude --id tools-claude --initial-prompt-file $P/prompt-claude.txt`. A fresh Claude Code config can ask about Code Mode first. When `./attn agent peek tools-claude` shows "No, start without it", answer with `wsctl input --id tools-claude --enter`, and the prompt runs. The call log shows `agent tools: seed_show by terminal <terminal> (session tools-claude): ok` and the same for `seed_note`, each followed by the line of its call, such as `attn_record by terminal <terminal> (session tools-claude) ran 1 commands, 0 changed something`. Peek shows "Called attn 2 times" and the note's id. `./attn seed notes $S` shows the note by `tools-claude`. The conversation's transcript is under `$ATTN_TOOL_HOME/.claude/projects`, and `~/.claude/projects` has no file of that name.
- **No credential in an argument.** Run `ps -eo args | grep -cE 't\.[0-9a-f-]{36}\.[0-9a-f]{64}'`: it prints `0`. `ps -eo args | grep -- '--mcp-config' | grep -o 'Bearer [$][{][A-Z_]*[}]'` prints `Bearer ${ATTN_AGENT_CREDENTIAL}`, the variable and not its value.
- **Codex calls a tool.** Run `wsctl add-session --cwd $P/work/codex --agent codex --label tools-codex --id tools-codex --initial-prompt-file $P/prompt-codex.txt`. Codex usually lists attn's deferred tools first. Then the call log shows a `seed_show` and a `seed_note` line for session `tools-codex`, each `ok`, and `./attn seed notes $S` shows the note by `tools-codex`. The "No credential in an argument" check above also covers Codex's arguments.
- **A plugin adapter calls a tool.** Run `./attn plugin install --path examples/plugins/sample-harness`. Wait until `./attn plugin list` shows `sample-harness` connected and healthy. Run `wsctl add-session --cwd $P/work/claude --agent sample --label tools-sample --id tools-sample --place`, then `wsctl input --id tools-sample --text '/tool attn_do {"script":"seed_note({seed: \"<S>\", text: \"Sample harness through the attn tools\"})"}' --enter`, with the seed written out. Peek shows `tool attn_do: changed:` and the note's line, and the call log shows `seed_note by terminal <terminal> (session tools-sample): ok`. The sample answers its `/tool` line itself, so no model runs. `./scripts/test-go.sh --packages -run 'TestAPluginHarnessThatAsksForAgentTools' ./internal/daemon` checks the spawn field with and without the capability, and resume.
- **A chat calls a tool.** With a Claude chat (no live Codex tool call has run), set up the chat as the **A chat on Claude Code** recipe of [harnesses.md](harnesses.md) says, and start it with a prompt that asks it to call `attn_record` with the script `return presence()` and reply with the `session_id`. `wsctl chat-rows --session <id>` shows a call row `attn: attn_record` and the session's id as the answer, and the call log shows `presence {} by chat <id> (session <id>): ok`. The `initialize` line in the chat's journal, `harness-hosts/*/agents/<id>-*/journal` in the instance's data folder, names the server in `mcpServers` and the instructions in `appendSystemPrompt`.
- **Agents on an outpost.** Drive the "Agent tools on an outpost" step of [outposts.md](outposts.md). It needs a second machine enrolled as an outpost, with Claude Code in a scratch home there, as [outposts.md](outposts.md)'s preconditions say. `./scripts/test-go.sh --packages -run 'TestAClaudeOnAnOutpost|TestAnOutpostAgentsCredential' ./cmd/attnd` covers the same calls with the fake agent.
- **A bell names a call.** With `tools-claude` running, run `./attn seed watch $S --session tools-claude` and `./attn seed note $S -m "Look at this" --ring`. Peek shows `📬 You have unread items in your attn inbox. Read them with \`attn_record({script: 'agent_inbox()'})\`.`, and the item reads `Read what changed with \`seed_show({seed: "<S>", since: <N>})\``.
- **Proof.** In `$P`, keep the call log, `./attn seed notes $S`, each `./attn agent peek` after its call, and the two `ps` counts. Name each file for its way in, such as `claude-peek.txt`.

## Contexts

- **Durability across restarts**: a terminal's credential survives daemon restarts, so the agent's next tool call succeeds.
- **Linux**: `/mcp` is served on the daemon's own port on every machine.
- **Outposts**: a session on an outpost calls that outpost's `/mcp`. Home commands run at the home as that session (refused with `home_unreachable` while the bridge is down); local commands run on the outpost even when disconnected.
- **Profiles**: calls act strictly within the calling session's profile and refuse or hide items in other profiles.
- **Harnesses**: Claude Code and Codex use terminal/profile credentials so calls follow the active session (including after `/clear`, `/agents`, `/resume`, and `/side`); Claude Code subagents act as their parent session. Chats use per-chat credentials (`claude`, `codex`, `agy`, `opencode`; `pi` uses CLI instructions without MCP). In Accept edits and Auto, a chat runs `attn_record`, `skill`, `ask`, `tell` and, in a bot chat that has it, `say` with no card and no reviewer, and leaves `attn_do` to the harness's own approval.
- **Compatibility across versions**: sessions launched before the four-tool consolidation receive guidance naming `attn_record`/`attn_do` if they call a retired per-command tool name. Sessions launched without MCP tools continue receiving CLI-worded notifications across daemon restarts until relaunched. Plugin adapters built on SDKs before 0.6.0 do not declare `agent_tools` and use the CLI.

## Tests

- Wire: `internal/daemon/agent_script_rules_wire_test.go`, `internal/daemon/agent_tools_wire_test.go`, `internal/daemon/agent_tools_*_wire_test.go`, `internal/daemon/codex_agent_tools_wire_test.go`, `internal/daemon/acp_chat_tools_wire_test.go`, `internal/daemon/chat_approved_tools_wire_test.go`, `internal/daemon/plugin_agent_tools_wire_test.go`, `internal/daemon/session_reads_profile_wire_test.go`.
- Stack: `cmd/attnd/agent_credential_arguments_stack_test.go`, `cmd/attnd/agent_tools_outpost_stack_test.go`, `cmd/attnd/agent_tools_delegate_outpost_stack_test.go`, `cmd/attnd/agent_tools_terminal_stack_test.go`, `cmd/attnd/plugin_agent_tools_stack_test.go`, `cmd/attnd/claude_mod_stack_test.go`, `cmd/attnd/claude_late_tools_stack_test.go`.
- Kernel: `internal/catalog/mention_test.go`, `internal/catalog/teaching_test.go`.

## Gotchas

- The daemon reads its environment once, at start. Append the wrappers to the env file first, then start the daemon in a later command: the command that appends still runs on the environment it sourced. Check the daemon's environment as the preconditions say before the first launch.
- Agents get your login shell's variables on top of the daemon's, and a wrapper's export wins over both.
- A note on the seed does not prove a tool call: an agent that runs `attn seed note` in its shell writes the same note under the same session. Only the `agent tools:` line proves the call. Working but wrong: the agent reports the note's id and the call log has no line for it.
- The credential in the line differs by harness: `by terminal <id>` for Claude Code and plugin adapters, `by chat <id>` for a chat. A request refused before it reaches a tool logs `agent tools: POST /mcp refused: <reason>` instead.
- An agent may read `skill` first. Each call still logs its own line.
- On the baseline the classifier is off, so a real harness's session can show `unknown` or stay on a state the classifier would have changed. The call log is the signal to wait on, not the session's state.
- Each real call spends tokens on your account. Keep prompts to one or two tool calls.
