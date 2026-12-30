# Agent tools

Agent tools let the agents that attn runs call attn through MCP tools instead of the `attn` CLI. Two tools, `attn_record` and `attn_do`, each run a script of attn's commands, in which a command such as `attn seed note` is the function `seed_note({seed, text})`. `ask`, `tell`, and `skill` are tools of their own. Every call acts as the session that made it, so any note, ask, or message from the call carries that session's name. See each feature's card for what its commands do, such as [garden.md](garden.md) for the seed commands.

- **People:**
  - The app has no list of an agent's tool calls. People instead see the results, such as a note by the agent on a seed, along with the harness's own lines, such as "Called attn" in Claude Code.
  - In a chat on Accept edits, a call to `attn_do` waits on a permission card for the user, while the other four tools run without a permission card ([harnesses.md](harnesses.md)).
  - In their own shell, people run `attn debug daemon-log --grep 'agent tools:'` to print one line for each command, each script, and each refused request ([diagnostics.md](diagnostics.md)).
- **Agents:**
  - `attn_record` runs a script whose commands only read or record work, while `attn_do` runs any script. Inside either script, `search` finds commands.
  - `skill` prints the map of what attn can do, the rules for one capability, or the rules for one command or family.
  - `ask` puts a question to the user, and `tell` sends the user a message ([asks.md](asks.md)).
  - An agent learns the map from its launch instructions and learns the rules of a script from the descriptions of the tools.
  - A harness that gets no tools uses the `attn` CLI, which has the same commands.
- **Triggers:** every launch and resume of an agent whose harness takes the tools. At launch or resume, attn hands the harness the address of its server and a credential for that terminal or chat.

## Differs

- **Harnesses:** each harness gets the tools in its own way.
  - `tools-claude`: Claude Code reads its credential from its environment. Claude Code is the only harness that shows an agent the pictures from `surface_shot` and `tile_shot`. Every other harness gets the path of the file. attn's mod in Claude Code holds the first turn for up to 8 seconds until the tools connect, so that the opening prompt can use them.
  - `tools-codex`: all Codex terminals in a profile share one credential, and each call names its conversation. Each call acts as the session of the named conversation, including after `/clear`, `/agents`, `/resume`, or `/side` ([shared-codex.md](shared-codex.md)).
  - `tools-plugin-driver`: a plugin's harness gets the tools only when its adapter declares `agent_tools` ([harnesses.md](harnesses.md)).
  - Every chat gets a credential of its own, on every harness, including Pi and Attnx.
  - A subagent acts as its parent's session.
- **Bots:** a bot's agents also get `ask_answer` and `ask_pass`, and the bot's own chat also gets `say`, `react` and `bot_msg`. attn approves these tools for every agent, but serves them only to bots ([bots.md](bots.md)).
- **What `attn_record` runs:** `module_run` and `tile_call` count as commands that act, because each can run anything. Even so, `attn_record` runs a module command that says `read_only`, and a tile method that declares the effect `read`.
- **Limits of one call:** a script runs at most 1,000 commands and lasts at most 50 seconds, and its answer holds at most 16 pictures. If a script reaches a limit or a command is refused, the changes that the script already made stay.
- **Restart:** a terminal's credential works for as long as the terminal lives, including after the daemon restarts. A session that started without the tools keeps getting messages with CLI commands until the session is reloaded.
- **Outposts:** `tools-outposts`: an agent on an outpost calls the outpost's own daemon. That daemon runs the commands that need the agent's machine and sends the other commands to the home as that session. While the home is unreachable, the commands for the home are refused with `home_unreachable`, while the commands that run on the outpost still work ([outposts.md](outposts.md)).
- **Profiles:** a call acts in its session's profile and cannot read or change anything in another profile.
- **Settings:** for a feature behind a setting, the map names its commands only while that setting is on. A running agent keeps the map it got at launch, but its next call already follows the current setting.

## Traps

- A note on a seed does not prove that a tool call ran, because an agent that runs `attn seed note` in its shell writes the same note as the same session. Only a line in the daemon log proves the tool call.
- The daemon log names who called: `by terminal <id>`, `by chat <id>`, or `by shared Codex conversation <id>`. A request with a wrong credential never reaches a tool and logs `POST /mcp refused:` instead.
- The mock agents never call a tool themselves. Instead, the checks read the credential that the stand-in got at launch and call the server with that credential.
- Because the shared Codex app-server keeps the program it started with, the Codex check waits until no Codex session is open in the profile and fails if one stays open.
- A real agent can call `skill` first, and each call writes its own line in the daemon log.
- Headless tasks are off on an instance, so a real harness's session can stay in the `unknown` state. Wait for the expected line in the daemon log, not for an agent state.

## By hand

Real harnesses prove what the stand-ins cannot: that the harness connects, offers the tools to its model, and asks for approval at the right time. Every prompt spends tokens, so ask for one or two calls.

Give each harness a scratch home, a trusted work folder, and a wrapper, then restart the daemon with both wrappers in its environment. Because the daemon does not pass `CLAUDE_CONFIG_DIR` or `CODEX_HOME` on, each wrapper exports its harness's home. Sign Claude Code in to the test account ([Sign in to real accounts](../SKILL.md#sign-in-to-real-accounts)). The test accounts have no Codex, so Codex uses a copy of your own sign-in, which [Cleanup](../SKILL.md#cleanup) removes along with the tool home.

```bash
T=$ATTN_TOOL_HOME && P=$(cd "$(mktemp -d /tmp/drive-attn-agent-tools.XXXX)" && pwd -P) && mkdir -p $T/.claude $T/.codex $T/bin $P/claude $P/codex
jq -n --arg w $P/claude '{hasCompletedOnboarding: true, projects: {($w): {hasTrustDialogAccepted: true, hasCompletedProjectOnboarding: true}}}' > $T/.claude/.claude.json
.agents/skills/drive-attn/scripts/sign-in.sh $T claude
cp ~/.codex/auth.json $T/.codex/ && printf '[projects."%s"]\ntrust_level = "trusted"\n' $P/codex > $T/.codex/config.toml
printf '#!/bin/sh\nexport CODEX_HOME=%s/.codex\nexec %s "$@"\n' $T "$(which codex)" > $T/bin/codex && chmod +x $T/bin/codex
echo "export P=$P ATTN_CLAUDE_EXECUTABLE=$T/bin/claude ATTN_CODEX_EXECUTABLE=$T/bin/codex" >> $DRIVE_ENV
```

Then stop the daemon and start it again in a new command. On Linux, check that the daemon's `/proc/<pid>/environ` names both wrappers before the first launch.

- **A real Claude Code or Codex calls the tools:** plant a seed, and start the harness in its work folder with `wsctl add-session --initial-prompt-file`. Have the prompt name the seed and ask the agent to read the seed with `attn_record`, note on the seed with `attn_do`, and use neither the shell nor the CLI. The daemon log shows `seed_show` and `seed_note` for that session, each `ok`, and `attn seed notes` shows the note. A new Claude Code home can ask about Code Mode first. If it does, answer "No, start without it", and the prompt runs.
- **The first turn waits for the tools:** because the prompt above is the first turn of a new session, `seed_show` in the daemon log proves that the tools were there in time.
- **An agent on an outpost:** follow "Agent tools on an outpost" in [outposts.md](outposts.md), which needs a second machine.
