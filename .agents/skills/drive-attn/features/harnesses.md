# Harnesses

attn runs Claude Code, Codex, and other coding agents as they are, with your own account, settings, and conversations. Each agent runs its harness in a terminal tile or a chat tile that attn draws. Pick a harness for each agent, set its program and models, and add more harnesses with plugins.

- **People:**
  - `session.new` opens the launcher with its harness list, and `session.newTerminal` opens the launcher on a shell. Running bare `attn` in a folder where no agent works starts the default harness there, or opens the launcher on that folder when no default is set.
  - **Settings:** Agents and models sets the default agent, programs, defaults, caps, auto-approve, prices, "Waiting seeds" ([garden.md](garden.md)), and "Ring on my own PR comments" ([pull-requests.md](pull-requests.md)). Models sets tiers, Plugins manages plugins, and `chat_agents_enabled` adds Chat and Approvals.
  - **Chat tile:** composer, timeline, waiting-call cards, model and permission chips, pasted or dropped files and pictures. The palette offers "Compact this chat".
  - **Sidebar:** each agent row shows its harness logo, which you can hide or show from the palette.
  - **Terminal tile:** a notice over a terminal warns of a shared conversation.
- **Agents:** agents run `attn plugin`, `attn connections` (never keys or account names), `attn settings`, `attn session transcript`, and `attn delegate` with a harness, in a chat if asked ([delegation.md](delegation.md)).
  - `plugin-driver`: a plugin harness gets attn's launch instructions and tools only when its adapter asks ([agent-tools.md](agent-tools.md), [agent-guidance.md](agent-guidance.md)).
- **Triggers:** attn starts each plugin with the daemon, restarts failed plugins, and stops removed ones. attn queries each harness for its models, downloads Attnx, and keeps Attnx current.

## Differs

- **Program lookup:** attn checks the setting, then `ATTN_*_EXECUTABLE`, then `PATH`, and finally attn's downloaded copy. Each machine picks its own programs. The home decides other harness settings.
- **Chat harnesses:** chats use Claude Code, Codex, agy, OpenCode, and Pi, plus Attnx while `attnx_chat_enabled` is on. Attnx takes a ChatGPT sign-in or a key in `attnx.openai_key`, `attnx.anthropic_key`, or `attnx.opencode_key`.
- **Permission modes:** agy, Claude Code, and Codex have Accept edits, Auto, and YOLO. OpenCode and Attnx lack Auto. Pi has YOLO alone and no menu. Moving a chat to a harness without its mode picks that harness's first mode and notes it in the timeline.
- **Who pays:** for Attnx, the model chip shows who pays, plus any different payer on a reachable outpost offering that model. "Providers" in the picker opens one machine's connections.
- **Start mode:** a chat from the launcher starts in Accept edits, or YOLO if the launcher's YOLO switch is on. The switch locks when the harness gives no choice.
- **New chats:** the model and effort under "Start on" apply only when the launch names no harness.
- **Branches:** Claude Code, OpenCode, Pi, and Attnx continue in any branch of a chat. Codex and agy truncate their conversation when branching, so an abandoned branch is read-only and the panel over the composer says why.
- **Switching harness:** switching waits for the reply to end. The new harness gets the first message it missed and as many newest messages as fit.
- **Codex conversation:** a Codex conversation opens in a chat or a terminal, not both. attn refuses a second open and names the session holding it.
- **Idle chat:** a Claude Code or Attnx chat stops its program after 15 idle minutes, and the next message resumes it.
- **States:** [agent-state.md](agent-state.md) describes how each harness reports what its agent does.
- **Slash commands:** typing `/` at the start of a word opens the harness's slash commands. Claude Code, Codex, and Pi mark which commands are skills.
- **Background tasks:** a Claude chat's commands and subagents, and an Attnx chat's commands, show over the composer after the turn ends. The agent reads working meanwhile, unless attn judges it waits on the user.
- **Failed run:** the card says what is wrong, such as "Account is out of credit", with a button per next step. While it is out of sight, a bar over the composer says the same. At the newest message, `⌘↩` takes the first step. The sidebar shows the chat as failed until it goes on, even after `/compact`. A stopped run ends on a line, with **Continue** unless the model is at its limit.
- **Attnx after a failure:** **Connect** and **Replace key** open the failed provider. Only a key accepted after the failure gives **Retry** in place of **Replace key**. After a different pick, the card shows the model, payer, and price. **Send** continues the run without sending the draft.
- **OpenCode Go at its limit:** a send leaves the draft editable. On “Your message is not sent”, **Send anyway** sends the current draft once. An answer to an earlier message leaves that warning in place. On a failed or stopped run, **Send anyway** continues the run instead. `⌘↩` opens the model picker. Neither a pick nor the reset sends the draft.
- **Live line:** press it or `mod+alt+c` to show folded calls and heading-only thoughts. Prose stays, as do calls that wait, run in the background, hold other calls, made a rule or were refused or cancelled.
- **Rules:** a session rule counts in its chat alone, while an "Always" rule applies to the profile.
- **Stash and prompt history:** chats in a profile share a stash that survives closing a chat. Prompt history keeps text alone.
- **Drafts:** a popped-out chat keeps its composer. Edits on two devices show both versions ([phones.md](phones.md)). At quit, pending uploads return as unsent drafts. Closing a chat drops its draft.
- **Files:** a file goes to the agent's machine, and the agent gets its path there. A folder goes only to an agent on the app's machine. If a file or picture cannot be brought, the message returns without that attachment. Removing a file does not stop its transfer.
- **Branch files:** ignored files always stay. attn skips copying a new folder that is too large and counts that folder in the change list. Closing the chat drops attn's copies.
- **Keyboard:** composer keys have no action id. With `vim_mode_enabled`, `j`, `k`, `gg`, and `G` walk the timeline and `i` enters the composer.
- **Narrow tile:** under 720 points, the branch tree covers the chat and closes when you pick a message.
- **Outposts:** when targeting an outpost, the launcher does not say a harness is missing or being checked. A plugin agent starts only under the home's planned plugin, and is refused if another plugin claims that harness there.
- **Profiles:** harness settings and plugins apply to all profiles.
- **Restart:** plugins restart and reclaim their agents. While its plugin is away, an agent keeps its input route: automated messages wait, while a person's typing still reaches the terminal.
- **Plugins:** plugins install from a folder, a `.tgz` archive, or a Git repository. `attn_api_version` in `attn-plugin.toml` names the target API, and older input reports are still accepted. A plugin can bring only modules, skills, or MCP servers.
- **Courier:** a courier sends at most 16 messages or 16 KB ahead of a screen that stops confirming, and can resume for two minutes. A client on another profile gets the same answer as for a missing chat, and changing profile drops its couriers.
- **Idle cost:** an idle chat draws nothing. The live line moves while a chat works, except with Reduce Motion on or while something covers the tiles.
- **Waiting call:** Claude Code can add "Why it asks". A subagent's call waits inside its parent's row.

## Traps

- In the model picker, moving to a harness with "Download" or "Sign in" shows its setup. Clicking or pressing `Return` on that harness starts setup at once.
- While attn checks for a harness on the machine, the launcher and Settings mark it "checking", and it can still be picked.
- A chat from `wsctl add-session --chat` starts on YOLO, which draws no cards. Pick Accept edits first.
- A card takes keys only while the composer lacks focus. When the card is not wholly in sight, the first `Return` scrolls to it, and the next answers.
- Sending a message while a call waits refuses that call. If a file is still transferring, the message is not sent and a notice says so.
- Finished calls fold into one row, so read them with `wsctl chat-rows`.
- The mock agents offer no slash commands.
- The mock Claude never says what became of a steer. A steer arriving right after a turn ends leaves the chat stuck working, so wait for each answer before sending more.
- A plugin that never connects shows "starting" for 60 seconds before attn restarts it. Updating or reloading that plugin is refused after the same wait, while a plugin that exits is refused at once.
- `attn plugin uninstall` and `disable` refuse while the plugin drives a session, calling it a "delegated run" even when it is not.
- A plugin's folder keeps the `bun install` lock file, so copy any plugin with a `file:` dependency to a new folder per install.
- Close Settings before opening the palette, because the palette's field lacks keyboard focus while Settings is open.
- Known fault: on Home reached from an empty desktop, `session.new` and "New" do nothing until the daemon next sends something.
- Known fault: opening Plugins before the app connects keeps the old list. Open the section again.

## By hand

Run real harnesses from a wrapper in `$ATTN_TOOL_HOME/bin` so they never read your sign-in, and point `<harness>_chat_executable` or `<harness>_terminal_executable` at that wrapper. For accounts, see [Sign in to real accounts](../SKILL.md#sign-in-to-real-accounts).

- **Long draft.** In a short tile, scroll a long list back to edit its first item. Check the last item and Send stay reachable.
- **A chat on Claude Code:** enable `chat_agents_enabled` and run `wsctl add-session --cwd <folder> --agent claude --chat --place`. The instance runs `mockClaudeChat.mjs`: `model` returns model and effort, `hold <name>` holds the turn until stopped, `noted <s> <words>` answers later rings, and anything else echoes.
  - For real Claude Code without an account, wrap the pinned CLI (`go run ./scripts/sdk-parity fetch`) with `CLAUDE_CONFIG_DIR` and `ANTHROPIC_CONFIG_DIR` in the tool home, a fake `ANTHROPIC_API_KEY`, `ANTHROPIC_BASE_URL` at your server running `internal/fakeclaudeapi`, and `HTTPS_PROXY` at a proxy refusing all hosts.
  - With a test account, ask the chat to run `attn presence --session-id` in its shell. It prints the chat's id.
- **A chat on Codex over ACP:** the instance runs `mockAcpCodexAgent.mjs`, with the Claude mock's `model`, `hold <name>`, and echo. For real Codex, wrap `codex-acp` (npm `@agentclientprotocol/codex-acp`) with `CODEX_HOME` in the tool home. Signed out, the first run fails with `Authentication required`.
- **agy, OpenCode and Pi over ACP:** the wrapper sets `HOME` and `XDG_CONFIG_HOME` in the tool home.
  - For agy, also set `DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent/test-accounts-no-bus`, or agy can overwrite your keyring. Because agy lacks a model flag, have the wrapper send `session/set_config_option` after `session/new`.
  - mise's shims refuse a foreign `HOME`, so run the path `mise which <tool>` prints.
  - Moving `HOME` cuts `attn` in the agent's shell off from the instance. For Pi, leave `HOME` unchanged and set `PI_CODING_AGENT_DIR` in the tool home. Going back in Pi needs `HOME` unchanged too.
  - Signed out, OpenCode still opens, while Pi's first run fails with `Authentication required`.
- **OpenCode in a terminal:** wrap real `opencode` with `OPENCODE_SIMULATE=1`, because its per-profile server takes the login environment. Fake `opencode` runs only in Go tests.
- **Branches on a real harness:** give the chat three facts, edit the second, and ask what it knows. The agent names only the first fact. With "Add a summary", it also names the others from the summary. A `codex-acp` older than attn downloads gives no rewind point, so messages have no "Edit".
- **A chat whose agent does not start:** the check breaks and restores `claude_chat_executable`. Do the same in a bot's chat, and the failure card names the bot ([bots.md](bots.md)).
- `chat-sign-in`: use the model picker and **Settings → Chat** to sign in and out, and download, update, and remove harnesses on the home and each outpost. This check needs a test account or a download. A sign-in terminal opens inside the picker, and `attn connections` follows.
- **Who pays for Attnx:** before starting the daemon, export `ATTN_ATTNX_CHAT_EXECUTABLE` naming a stub printing `attnx 0.1.7` for `--version`, `{}` for `account`, `[]` for `models --all`, and `{"changed":false,"failed":{}}` for `refresh`. Also export `ATTN_ATTNX_TEST_SERVER` naming a server answering `GET /inference/v1/models` with `{"data":[]}` and `GET /inference/go/v1/usage` with 403 and `{"error":{"type":"EntitlementError"}}`. Enable both chat settings and pipe a key to `attn settings set attnx.opencode_key -`. The notice says the key has no Go subscription, and `attn connections` reads `unsubscribed` for OpenCode Go and `connected` for OpenCode until the key is emptied.
- **Connecting a provider in a chat:** use the server above, with the stub running `./scripts/fakeagent` (`go build` it) for every command except `--version`. Beside that binary, `fakeagent.json` with `{"control":"<socket>"}` names your Unix socket replying to each line with `{"jsonrpc":"2.0","id":<its id>,"result":null}`. In an Attnx chat with no connection and `new_chat_model` empty, type `model` and press `Return` twice. Paste a made-up `oc_sk_` key in search: only `settings.route-picker.key` shows the key, and `attn connections` says `none` while the server returns 401. With a good key, pick a model of OpenCode. "Use this model for new chats?" shows: Yes sets `new_chat_model`, Undo empties it.
- **Recovering an Attnx run:** with the same fake, return 200 for `GET /v1/models`. Save `sk-refused` as `attnx.anthropic_key`. Send `model` to an Anthropic model, replace the key on the card, and press **Retry**. Send `noCredit` for another failure. Pick a model with a different payer and press **Send** on the card.
- **Go limit:** have that usage endpoint return 200 with `usage.rolling`, `usage.weekly`, and `usage.monthly`. Each has `status`, `percent`, and a future RFC 3339 `resetsAt`. Use `rate-limited` and 100 for rolling, `ok` and 0 for the others. Save a fresh OpenCode key. Try to send on Go and edit the draft before pressing **Send anyway**. Try again and switch to OpenCode. Check `wsctl chat-rows` before pressing Enter. To check a stopped run, send `gate <fifo>` on Go before the limit, stop it, then save a key at its limit. Check that `⌘↩` opens the picker and **Continue** returns at the reset.
- **A chat on an outpost** ([outposts.md](outposts.md)): set `claude_chat_executable` on the outpost to a mock with its `claude.accounts.json` at the same relative path. Send a picture over 255 KiB. Then send a file of several hundred megabytes: the queue tray shows "Sending" with a percentage, "Take back" returns the message, and the reply's path has the file's `sha256sum`. Cut the bridge: `wsctl chat --courier` ends naming the outpost, and resuming after reconnect gets only the gap.
- **Browse in Plugins:** clicking Browse in Plugins opens the system file dialog.
- **A bare `attn` on macOS:** this command opens the app through macOS and takes focus, so run it in a VM.
