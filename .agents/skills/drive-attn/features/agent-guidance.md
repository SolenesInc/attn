# Agent guidance

Agent guidance is the text that attn gives an agent when it starts it: mostly text about attn itself, so that the agent knows what attn can do and how to work with the user and with other agents, and also the instructions that the user wrote for the agent's profile. When an agent starts, it receives launch instructions. The launch instructions hold the rules for working with attn, attn's map, which is a list of needs with the commands that meet them, and, while the profile has its own, the profile's instructions. A reference holds the longer rules for one capability, and an agent reads a reference only when it needs those rules.

- **People:**
  - The app has no page that shows what attn told an agent. **Settings → Agents and models** shows only whether a harness takes launch instructions.
  - **Settings → Instructions** gives the shown profile a text of its own, which attn puts last in the launch instructions of every agent in that profile. `settings.instructions.editor` edits the file that the setting `profile.instructions.file` names, and saves 0.7 seconds after the last key.
  - In their own shell, people run `attn skill` or `attn --help` to read the map, and `attn prompts` to preview any text that attn composes for an agent or a model. All three commands also work when no daemon is running.
- **Agents:**
  - An agent that has attn's tools reads the map in its launch instructions and calls `skill` for a reference, for the rules of one command, or for the commands of a family ([agent-tools.md](agent-tools.md)).
  - For an agent without attn's tools, the same map lists shell commands instead, and the agent runs `attn skill` with `--reference` or `--list`.
  - Because the launch instructions do not state the session's id, `attn presence` tells an agent which session it is.
- **Triggers:**
  - Whenever attn starts, resumes, or reloads an agent, attn composes the launch instructions again.
  - When the daemon starts, or when a harness's program changes in Settings, attn replaces the `attn` skill that earlier versions installed in `~/.claude/skills` and `~/.agents/skills` with a pointer to `attn --help` and `attn skill`. If either `attn` skill folder holds any file that attn did not install, attn leaves that whole folder as it is.

Guidance about one feature lives under that feature: [garden.md](garden.md), [asks.md](asks.md), [vents.md](vents.md), [crew.md](crew.md), [bots.md](bots.md), [delegation.md](delegation.md), [shared-codex.md](shared-codex.md), and [markdown.md](markdown.md).

## Differs

- **Attn's tools:** for an agent that has attn's tools, the launch instructions name functions such as `seed_tend`. For an agent without attn's tools, the launch instructions name shell commands such as `attn seed tend`. With attn's tools, the launch instructions also leave out the longer explanations of commands, because the agent reads those with `skill`.
- **Settings:** for a feature that is off by default, such as surfaces, its line appears in the map only while its setting is on. `attn skill` and `attn --help` show only the lines that do not depend on a setting, so a new agent's map can be longer than the map those commands show.
- **The profile's own instructions:** the text is sent only while `profile.instructions` is `own`, and only its first 16 KB. The file stays when the switch goes back to `shared`.
- **When guidance changes:** a running agent's launch instructions do not change by themselves.
  - A Claude Code agent in a terminal reads the current text when it is resumed or reloaded.
  - For a Claude Code chat, attn restarts the harness before the next message, so the chat reads the current text with that message.
  - A resumed Codex conversation is loaded with the current text, but its model reads that text only after the next compaction. Because of that, a Codex chat also receives the changed text in front of its next message.
  - A reference always comes from the build that answers the command.
- **Harnesses:**
  - Claude Code receives the launch instructions as an addition to its system prompt. Only in a terminal is Claude Code told that its own `ListAgents` and `SendMessage` tools are not attn's.
  - Codex receives the launch instructions as developer instructions, after the user's own. If a Codex agent has attn's tools and its conversation no longer holds the map, attn adds the map before the next message.
  - OpenCode receives the launch instructions as a message when attn creates its conversation. Resuming or reloading that conversation does not send them again.
  - A plugin harness receives launch instructions only when its adapter declares `launch_instructions`, and receives attn's tools only when its adapter declares `agent_tools`.
- **Subagents:** a subagent of a Claude Code agent that has attn's tools receives the map, but not the rest of the launch instructions. A forked subagent already has its parent's prompt, so attn adds nothing to it.
- **Crew and bots:** a crew member's launch instructions begin with who the member is and what its member home holds. A bot has rules of its own for asking the user and for starting workers, one set in its own chat and one in its routines' chats, in place of the shared ones. A bot's worker receives none of the shared rules about asking the user, trusting other agents, and delegation, because its opening message holds its own rules.
- **Instances:** only production and `dev` replace the retired `attn` skill. Any other named instance leaves the skills folders alone unless its daemon runs with `ATTN_AUTOMATION=1`, `ATTN_HARNESS_SKILL_SYNC=1`, and `ATTN_TOOL_HOME` set.

## Traps

- `attn prompts` is a preview, not proof that an agent received the rendered text. Each input you leave out counts as false or absent, so a plain `attn prompts render session launch` lacks the garden rules and the map lines that every real launch carries. For proof, read what a stand-in agent received, as the checks do.
- Guidance texts are part of the build. After you edit one, `make build` changes what `./attn prompts` shows. `./attn skill` changes only after the instance's daemon restarts on the new build, and an agent reads the new launch instructions only after it starts again.
- `attn session instructions` does not print what attn told a session. Instead, it asks a model a question about a Codex conversation ([ledger.md](ledger.md)).
- In the instance shell, `./attn presence` reports that the shell is not running inside attn and exits 1. That answer is right, because the env file removes the variables that mark a session.
- The mock Codex keeps no copy of the launch instructions in its conversation, so attn adds the map before the first message. On a real Codex, attn does not add the map before the first message. The Codex check uses that behavior to stand in for a compaction.
- The check for the retired skill needs an installed app because it restarts the daemon from that app. The check writes only below `$ATTN_TOOL_HOME`. It also reads an old version of the skill from the repository's history, so it fails in a shallow clone.

## By hand

- **An agent that wraps up:** these steps test a model's judgment, so they need a real Claude Code and a real Codex that are signed in ([Sign in to real accounts](../SKILL.md#sign-in-to-real-accounts) covers Claude Code).
  - Tell a fresh agent "close yourself". Its session closes, and the ledger shows the session as closed.
  - Give another agent a seed that it can finish. After the agent reports, say "wrap up". The agent harvests the seed and the session closes.
  - Leave a third agent with a decision that only you can make, and ask "can I close you?". The agent opens an ask and stays open. After you answer the ask, the agent acts on the answer and closes without another request.
- **A real compaction in Codex:** this step needs a real Codex that is signed in. Start an agent, change a setting that adds a line to the map, reload the agent, and compact the conversation. Then ask the agent which command meets the new need. The agent names the command from the new line.
