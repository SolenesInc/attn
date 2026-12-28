# Harnesses

Bring your own harness: attn runs Claude Code, Codex and other coding agents as they are, with the user's own account, settings and conversations. An agent runs its harness in a terminal tile, or in a chat tile that attn draws. People pick a harness for each agent, set its program and models, and add harnesses with plugins.

- **People:**
  - `session.new` opens the launcher with its harness list, and `session.newTerminal` opens it on a shell. A bare `attn` in a folder where no agent works starts the default harness there, or opens the launcher with that folder when there is no default.
  - **Settings:** Agents and models (default agent, programs, defaults, caps, auto-approve, prices, "Waiting seeds" ([garden.md](garden.md)), "Ring on my own PR comments" ([pull-requests.md](pull-requests.md))), Models (tiers), Plugins, and with `chat_agents_enabled` on, Chat and Approvals.
  - Chat tile: the composer, the timeline, a waiting call's card, the model chip, the permission chip, and files or pictures dropped or pasted. The palette has "Compact this chat" while a chat tile is active.
  - Sidebar: each row's harness logo, which the palette hides and shows. A notice over a terminal warns of a shared conversation.
- **Agents:** `attn plugin`, `attn connections` (never keys or account names), `attn settings`, `attn session transcript`, and `attn delegate` with a harness, in a chat if asked ([delegation.md](delegation.md)).
  - `plugin-driver`: a plugin's harness gets attn's launch instructions and tools only when its adapter asks for them ([agent-tools.md](agent-tools.md), [agent-guidance.md](agent-guidance.md)).
- **Triggers:** attn starts each plugin with the daemon, restarts one that fails, and stops it on removal. attn asks each harness for its models. It downloads Attnx and keeps it current.

## Differs

- **Program:** the setting comes first, then the `ATTN_*_EXECUTABLE` variable, then `PATH`, then the copy that attn downloaded. Each machine has its own programs. The home decides the other harness settings.
- **Chat harnesses:** Claude Code, Codex, agy, OpenCode and Pi, and Attnx while `attnx_chat_enabled` is on. Attnx takes a ChatGPT sign-in or a key in `attnx.openai_key`, `attnx.anthropic_key` or `attnx.opencode_key`.
- **Permission modes:** agy, Claude Code and Codex have Accept edits, Auto and YOLO. OpenCode and Attnx lack Auto. Pi has YOLO alone and no menu. A chat moved to a harness without its mode takes that harness's first one, and the timeline says so.
- **Who pays:** for Attnx the model chip also shows who pays, and a different payer on a reachable outpost that offers the same model. "Providers" in the picker opens the connections of one machine.
- **Start mode:** a chat from the launcher starts on Accept edits, or on YOLO while the launcher's YOLO is on. That switch is locked where the harness gives no choice.
- **New chats:** the model and effort of "Start on" apply only when the launch names no harness.
- **Branches:** Claude Code, OpenCode, Pi and Attnx go on in any branch of a chat. Codex and agy cut their own conversation, so a branch that was left can only be read, and the panel over the composer says why.
- **Switching harness:** a switch waits for the reply to end. The new harness is told the first message that it missed and as many of the newest as fit.
- **Codex conversation:** it is open in a chat or in a terminal, not both. attn refuses the second and names the session that holds it.
- **Idle chat:** a Claude Code or Attnx chat stops its program after 15 idle minutes, and the next message resumes it.
- **States:** how each harness reports what its agent does is in [agent-state.md](agent-state.md).
- **Slash commands:** `/` at the start of a word opens the harness's own. Claude Code, Codex and Pi say which are skills.
- **Background tasks:** a Claude chat's commands and subagents, and an Attnx chat's commands, show over the composer after the turn ended. The agent reads working meanwhile, unless attn judges that it waits on the person.
- **Failed run:** the card is headed by the harness that did not start, or in a bot's chat by the bot. A run that failed later reads "The run failed", with the kind of failure as a sentence under it, such as "The agent is signed out." Retry stands on the newest card only. A stop or a usage limit ends the run on a line.
- **Live line:** the line over the composer stands for the calls of a working chat. A call stays in the timeline while it waits, or when it was refused, was cancelled, made a rule or holds a subagent's calls.
- **Rules:** a rule for the session counts in its chat alone. An "Always" rule belongs to the profile. The stash belongs to the profile too, so a chat can take a message that another chat stashed, also one that is closed. The prompt history keeps words alone.
- **Drafts:** a chat popped out to a window takes its composer along. A draft changed on two devices shows both versions ([phones.md](phones.md)). A message that waited for an upload at a quit comes back to the composer and is not sent. A draft goes when its chat closes.
- **Files:** a file goes to the agent's machine and the agent gets its path there. A folder goes only to an agent on the app's own machine. When a file or picture cannot be brought, the message comes back without it. Removing a file does not stop its transfer.
- **Files of a branch:** ignored files always stay. attn keeps no copy of a new folder that is too large, and the list of changes counts it. Closing the chat drops attn's copies.
- **Keyboard:** a chat's keys work in its composer and have no action id. With `vim_mode_enabled` on, `j`, `k`, `gg` and `G` walk the timeline, and `i` enters the composer.
- **Narrow tile:** under 720 points the tree covers the chat, and choosing a message closes it.
- **Outposts:** with an outpost as the target, the launcher does not say that a harness is missing or being looked for. A plugin's agent starts only under the plugin that the home planned, and is refused when another plugin claims that harness there.
- **Profiles:** harness settings and plugins apply to all profiles.
- **Restart:** plugins start again and reclaim their agents. An agent keeps its input route while its plugin is away, and automated messages wait for the plugin. What a person types still reaches the terminal.
- **Plugins:** a plugin comes from a folder, a `.tgz` archive or a Git repository. `attn_api_version` in `attn-plugin.toml` names the API that a plugin targets. An older input report is still accepted. A plugin can bring only modules, skills or MCP servers.
- **Courier:** a screen that stops confirming gets at most 16 messages or 16 KB ahead. A courier can resume for two minutes. A client on another profile gets the answer for a chat that does not exist, and one that changes profile loses its couriers.
- **Idle cost:** an idle chat draws nothing. The live line moves while a chat works, but not with Reduce Motion on or while something covers the tiles.
- **Waiting call:** Claude Code can add "Why it asks". A subagent's call waits inside its parent's row.

## Traps

- In the model picker, keys that move to a harness with "Download" or "Sign in" show its setup. A press or `Return` on it starts that at once.
- While attn looks for a harness on the machine, the launcher and Settings mark it "checking", and it can be picked.
- A chat from `wsctl add-session --chat` starts on YOLO, which draws no cards. Pick Accept edits first.
- A card takes keys only while the composer lacks the keyboard. When the card is not wholly in sight, `Return` first scrolls to it, and the next press answers.
- A message sent while a call waits refuses that call. When a file of the message is still on its way, the message is not sent, and a notice says so.
- A chat has branches only when its daemon started with `ATTN_CHATS_IN_SESSIONS=1`. Export it in the env file first, or the checks about branches fail and say so.
- Finished calls fold into one row, so read them with `wsctl chat-rows`. The mock agents offer no slash commands.
- The mock Claude never says what became of a steer. One that arrives just after its turn ended leaves the chat working for good, so wait for each answer before you send more.
- A plugin that never connects shows "starting" for 60 seconds, then attn restarts it. An update or reload of one is refused after the same wait. A plugin that exits is refused at once.
- `attn plugin uninstall` and `disable` refuse while the plugin drives a session, and call it a "delegated run" also when it is not.
- A plugin's folder keeps the lock file of `bun install`. Copy a plugin with a `file:` dependency to a new folder for each install.
- Close Settings before you open the palette. With Settings open, the palette's field has no keyboard.
- Known fault: on Home, reached from an empty desktop, `session.new` and "New" do nothing until the daemon next sends something.
- Known fault: Plugins opened before the app is connected keeps the old list. Open the section again.

## By hand

A real harness runs from a wrapper in `$ATTN_TOOL_HOME/bin`, so that it never reads your own sign-in. Name the wrapper in `<harness>_chat_executable` or `<harness>_terminal_executable`. To use an account, see [Sign in to real accounts](../SKILL.md#sign-in-to-real-accounts).

- **A chat on Claude Code:** turn `chat_agents_enabled` on and run `wsctl add-session --cwd <folder> --agent claude --chat --place`. The instance runs `mockClaudeChat.mjs`: `model` answers with the model and effort, `hold <name>` holds the turn until a stop, `noted <s> <words>` answers later rings, and anything else is echoed.
  - For the real one with no account, wrap the pinned CLI (`go run ./scripts/sdk-parity fetch`) with `CLAUDE_CONFIG_DIR` and `ANTHROPIC_CONFIG_DIR` in the tool home, a fake `ANTHROPIC_API_KEY`, `ANTHROPIC_BASE_URL` at a program of your own that serves `internal/fakeclaudeapi`, and `HTTPS_PROXY` at a proxy that refuses every host.
  - With a test account, ask it to run `attn presence --session-id` in its shell. It prints the chat's id.
- **A chat on Codex over ACP:** the instance runs `mockAcpCodexAgent.mjs`, with `model`, `hold <name>` and the echo of the Claude one. For the real one, wrap `codex-acp` (npm `@agentclientprotocol/codex-acp`) with the tool home's `CODEX_HOME`. Signed out, the first run fails with `Authentication required`.
- **agy, OpenCode and Pi over ACP:** the wrapper sets `HOME` and `XDG_CONFIG_HOME` in the tool home.
  - For agy also set `DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent/test-accounts-no-bus`, or it can overwrite your keyring. It has no model flag, so have the wrapper send `session/set_config_option` after `session/new`.
  - mise's shims refuse a foreign `HOME`. Run the path that `mise which <tool>` prints.
  - A wrapper that moves `HOME` cuts `attn` in the agent's shell off from the instance. For Pi, leave `HOME` and set `PI_CODING_AGENT_DIR` in the tool home. Going back needs that too.
  - Signed out, OpenCode still opens, and Pi's first run fails with `Authentication required`.
- **OpenCode in a terminal:** wrap the real `opencode` with `OPENCODE_SIMULATE=1`, because its server for the profile takes the login environment. The fake `opencode` runs only inside Go tests.
- **Branches on a real harness:** give it three facts, edit the second and ask what it knows. It names the first alone. With "Add a summary", it also names the others from the summary. An older `codex-acp` than attn downloads gives no place to go back to, so its messages have no "Edit".
- **A chat whose agent does not start:** the check breaks and mends `claude_chat_executable`. In a bot's chat do the same, and the card names the bot ([bots.md](bots.md)).
- `chat-sign-in`: the model picker and **Settings → Chat** sign in and out, and download, update and remove a harness, on the home and each outpost. It needs a test account or a download. A sign-in terminal opens inside the picker, and `attn connections` follows.
- **Who pays for Attnx:** before the daemon starts, export `ATTN_ATTNX_CHAT_EXECUTABLE` at a stub that prints `attnx 0.1.7` for `--version`, `{}` for `account`, `[]` for `models --all` and `{"changed":false,"failed":{}}` for `refresh`, and `ATTN_ATTNX_TEST_SERVER` at a server that answers `GET /inference/v1/models` with `{"data":[]}` and `GET /inference/go/v1/usage` with 403 and `{"error":{"type":"EntitlementError"}}`. Turn on both chat settings and pipe a key to `attn settings set attnx.opencode_key -`. The notice says that the key has no Go plan, and `attn connections` says "OpenCode balance" until the key is emptied.
- **Connecting a provider in a chat:** use the server above, and let the stub run `./scripts/fakeagent` (`go build` it) for every command but `--version`. Beside that program, `fakeagent.json` with `{"control":"<socket>"}` names a Unix socket of yours that answers each line with `{"jsonrpc":"2.0","id":<its id>,"result":null}`. In an Attnx chat with no connection and `new_chat_model` empty, type `model` and press `Return` twice. Paste a made-up `oc_sk_` key in the search: only `settings.route-picker.key` shows it, and `attn connections` says `none` while the server answers 401. With a good key, pick a model under "Pay as you go" and send. "Start new chats on it too" then sets `new_chat_model`.
- **A chat on an outpost** ([outposts.md](outposts.md)): `claude_chat_executable` there names a mock with its `claude.accounts.json` at the same relative path. Send a picture over 255 KiB. Send a file of some hundred megabytes: the queue tray says "Sending" with a percentage, "Take back" returns the message, and the path in the reply has the file's `sha256sum`. Cut the bridge: `wsctl chat --courier` ends and names the outpost, and a resume after it returns gets only the gap.
- **Browse in Plugins:** opens the system's file dialog.
- **A bare `attn` on macOS:** it opens the app through the system and takes the focus, so use a VM.
