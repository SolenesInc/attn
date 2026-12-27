# agy

agy runs in a chat, behind `chat_agents_enabled`. Rules for adding
claims: [Harness behavior](../harnesses.md).

## Chat

Runs `agy acp` over stdio (versions are agy's; attn-side config lives in
`rust/attn-adapters/src/chatdef.rs`). Live turn measured: yes.

- **Tools:** `initialize` states no `mcpCapabilities`, yet `session/new`
  takes an HTTP server: a turn on a test account called attn's `presence`
  and answered with the chat's name `[1.5.24]` (probe on 2026-12-08). The
  definition's `HTTPTools` says so, since the capability does not.
- **Instructions:** `initialize` states `_meta.antigravity.systemPrompt.append`
  and no `sessionCapabilities.systemPrompt` `[1.5.24]`, so attn appends its
  launch instructions there (the definition's `InstructionsMeta`). agy keeps
  the append of `session/new` for the life of the session and adds a later
  one beside it, while the append of a `session/resume` or `session/load`
  replaces that of the one before. So attn opens a new session with no append
  and no servers, and resumes it at once with both. `session/resume` answers
  with the same result as `session/new`. `[1.5.25, 1.5.27]`
- **A late append:** the first request after an open can miss its append. It
  went out with none in 0 or 1 of 60 new sessions, with the append on
  `session/new` or on the resume, and with the previous resume's in 13 to 23
  of 40 resumes of one session `[1.5.27]`. Every second request carried the
  current one (40 of 40), and so did every first request sent 1 s after the
  resume (80 of 80). No message says when agy has applied it.
- **The intent map and subagents:** agy gives the model no MCP server
  instructions, so the map goes in the launch instructions (`MapAtLaunch`).
  A `self` subagent gets the same system prompt; `research` gets neither the
  append nor any attn tool. 1.5.25 lists each attn tool to the model, as
  `mcp_attn_attn_record`. 1.5.27 lists the names in the system prompt and one
  tool, `call_mcp_tool`. On 1.5.27 `self` has that tool only in a session
  that was resumed before its first prompt (6 of 6, against 0 of 6), and its
  calls run as the chat's session, under the same approvals.
  `[1.5.25, 1.5.27]`
- **Steering is a second prompt:** `initialize` states no steering. A second
  `session/prompt` joins the running turn (`SteersByPrompt`): agy answers the
  first `end_turn` at once and the second when the turn ends, in 4 of 4 live
  turns on 2026-12-22 `[1.5.25]`. A cancel then answers the second
  `cancelled`, runs nothing more, and keeps its words in the conversation (2 of
  2). `reject_once` ends the turn, so the words of a refusal go as the next
  prompt (3 of 3). A second prompt while a permission request waits was not
  measured, so attn holds a steer until it is answered.
- **No own turns:** agy runs a background command, and a one-time or
  recurring `/schedule`, inside the prompt that started it, and answers that
  prompt only when the work ends. Probe on 2026-12-08: no update arrived with
  no prompt open `[1.5.24]`. A user sees the chat working until the work
  ends or they stop it, and a stop ends the schedule with the prompt. 1.5.24
  starts no turn of its own, so no turn ends without a Stop hook.
- **No going back:** `initialize` states `fork` with no way to name a message
  and no cursors `[1.5.24]`, and `/rewind` exists only in agy's terminal
  `[1.5.25]`, so its chats offer no going back.
- **A late end after a stop:** after it answers a cancelled prompt
  `cancelled`, agy sends one more `tool_call_update` that fails the stopped
  call `[1.5.24]`. attn applies it to the call in the run that ended and
  opens no work for it.
- **Permissions:** request ids are strings (`"1"`), and each request in the
  probe offered only `allow_once` and `reject_once`. A shell call's command is
  in `rawInput.CommandLine` `[1.5.24]`. `accept-edits` edits on its own and
  asks before each shell command, and `auto` asks before none, unless the
  user's settings hold `toolPermission: always-proceed`: agy then asks about
  nothing in either mode, `rm -r` included, and `agy acp --settings` opened no
  session to override it. attn uses `accept-edits` for Accept edits and YOLO.
  Probes on 2026-12-21 `[1.5.25]`.
- **MCP calls ask in every mode:** in `auto` as in `accept-edits`, agy sends a
  request for each MCP call, with `toolCall.name` as `mcp_<server>_<tool>`, such
  as `mcp_attn_attn_record`. attn answers yes at once when that name is in the
  definition's `approved_tools`: `attn_record`, `skill`, `ask`, `tell` and `say`.
  `attn_do` and other servers' tools get a card. Live turns on 2026-12-22, which
  called all of them but `tell` and `say` `[1.5.25]`. In 1.5.27 every MCP call is named
  `call_mcp_tool`, with `ServerName` and `ToolName` in `rawInput` `[1.5.27]`.
  `agy_server_tool` in `chatdef.rs` reads both forms, for the row and for the
  approval. A turn of
  each version is in `internal/fakeagent/journals/agy.journal`; the 1.5.27 one
  ran against a local stand-in for the model.
- **Model and sign-in:** `session/new` offers config options of category
  `model` and `thought_level` (`low`, `medium`, `high`, `xhigh`), so a chat
  picks both `[1.5.24]`. `thought_level`
  offers the current model's efforts alone: of 8 models on 2026-12-15, the
  three `gemini-pro-orchestrator` models offer none and `gemini-4-carbon`
  lacks `xhigh` `[1.5.24]`. `models.availableModels` also lists ids such as
  `gemini-4-neon-high`, which attn does not read. attn's probe sets its
  session to each model in turn and reads `thought_level` from each answer
  (`EffortsBySwitching`): 8 switches took 38 ms, and a session opened after a probe that ended on `claude-sonnet-5-5` still started on `gemini-4-neon`. agy signs in through the
  keyring and `~/.config`: run it with `HOME` and `XDG_CONFIG_HOME` in a
  tool home and `DBUS_SESSION_BUS_ADDRESS` naming no socket, or it uses and can overwrite the
  user's own sign-in `[1.5.24]`.
- **Its own login:** with the client's `auth.terminal`, `initialize` adds
  `terminal-login` of type `terminal` with args `--login` ("Log in with
  your Google account by pasting a code in a terminal; works over SSH"), so
  attn runs `agy acp --login` in a terminal. Signed out, `session/new`
  answers -32000 `Authentication required` `[1.5.24]` (probe on
  2026-12-08).
- **Skills:** a skill in `~/.agents/skills` is listed in
  `available_commands_update` after `session/new` `[1.5.24]`, with nothing
  that tells it from agy's own commands `[1.5.18]`.
- **Download:** Google's updater names the newest agy for each platform at
  `…/manifests/<os>_<cpu>.json`, with the archive and its sha512;
  the archive holds one program, `antigravity`, which answers `--version`
  and `acp` as agy does, its `initialize` listing the same `terminal-login`
  `[1.5.27]` (probe on 2026-12-09). The manifest names only the newest, so
  attn pins 1.5.27; agy updates itself in place once it runs, so attn never offers Update for it: the
  pinned version would replace a newer one.
- **No sign-out:** neither `agy --help` nor `agy acp --help` lists a logout
  `[1.5.27]` (probe on 2026-12-10), so attn hides Sign out for it.
  `initialize` states `agentCapabilities.auth.logout` `[1.5.24]`, which
  attn does not call.
