# agy

agy runs in a chat, behind `chat_agents_enabled`. Rules for adding
claims: [Harness behavior](../harnesses.md).

## Chat

The chat adapter runs `agy acp` over stdio, with the ACP adapter
[Claude Code's chat](claude.md#chat) uses; this part lists where agy
differs. agy starts no work by itself, so attn opens no run for what it
sends with no prompt open (`OwnWork`). It marks no command it leaves running,
as Claude Code does, so attn cannot tell an idle agent from one whose command
still runs, and keeps the agent while its chat is open (`MarksBackground`).
Versions are agy's. The fake plays attn's own journal of agy
(`internal/fakeagent/journals/`).

- **Skill folder attn fills:** `~/.agents/skills`.
- **Stops when idle:** no.
- **Live turn measured:** yes.

- **Tools:** `initialize` states no `mcpCapabilities`, yet `session/new`
  takes an HTTP server: a turn on a test account called attn's `presence`
  and answered with the chat's name `[1.5.24]` (probe on 2026-12-08). The
  definition's `HTTPTools` says so, since the capability does not.
- **Instructions:** `initialize` states `_meta.antigravity.systemPrompt.append`
  and no `sessionCapabilities.systemPrompt`, so attn appends its launch
  instructions as `_meta.antigravity.systemPrompt.append` on `session/new`
  and `session/load` `[1.5.24]` (the definition's `InstructionsMeta`).
- **No own turns:** agy runs a background command, and a one-time or
  recurring `/schedule`, inside the prompt that started it, and answers that
  prompt only when the work ends. Probe on 2026-12-08: no update arrived with
  no prompt open `[1.5.24]`. A user sees the chat working until the work
  ends or they stop it, and a stop ends the schedule with the prompt. 1.5.24 starts no turn of its own,
  so its definition leaves `OwnWork` unset and no turn ends without a Stop
  hook.
- **A late end after a stop:** after it answers a cancelled prompt
  `cancelled`, agy sends one more `tool_call_update` that fails the stopped
  call `[1.5.24]`. attn applies it to the call in the run that ended and
  opens no work for it.
- **Permissions:** request ids are strings (`"1"`), and each request in the
  probe offered only `allow_once` and `reject_once` `[1.5.24]`.
- **Model and sign-in:** `session/new` offers config options of category
  `model` and `thought_level` (`low`, `medium`, `high`, `xhigh`), so a chat
  picks both as a chat on Claude Code does `[1.5.24]`. `thought_level`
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
  `available_commands_update` after `session/new` `[1.5.24]`.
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
