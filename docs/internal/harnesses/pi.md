# Pi

Pi runs in a chat, behind `chat_agents_enabled`. Rules for adding
claims: [Harness behavior](../harnesses.md).

## Chat

Runs `pi-acp` over stdio (versions are `pi-acp`'s; `pi-acp` runs `pi` over
pi's own RPC; attn-side config lives in
`internal/harness/internal/chatdef/chatdef.go`). Live turn measured: yes,
two turns signed in to OpenAI with a ChatGPT account, on 2026-12-16
`[0.0.36, pi 1.3.0]`.

- **No tools:** pi-acp states `mcpCapabilities.http` false and keeps a
  session's `mcpServers` without passing them to pi
  (`dist/index.js`) `[0.0.36]`, so a stdio server would not reach pi
  either. attn names none.
- **Instructions:** pi-acp states no `sessionCapabilities.systemPrompt`
  `[0.0.36]`, so attn puts its launch instructions in front of the first
  prompt of each session, worded for the `attn` command.
- **Steering:** `_session/steering` behaves as
  [codex-acp's](codex.md#turns-and-sign-in) does. pi-acp answers
  `injected` once pi has queued the steer, pi reads its queue between two
  steps, and a cancel drops what it has not read. pi-acp does not say when pi
  read one, so after a stop attn puts every steer of the stopped run in front
  of the next prompt (`StopDropsSteers`), and pi can get one twice. Measured on 2026-12-22 against a scripted OpenAI server
  `[0.0.36, pi 1.3.0]`.
- **Compaction:** pi-acp sends no `compaction_update`. Its automatic
  compaction is only two `agent_message_chunk` texts, and a manual one
  sends nothing (`dist/index.js`) `[0.0.36]`. So attn logs no notice for
  Pi's own compactions, and does not put its instructions in front of the
  next prompt after them.
- **The `attn` command:** pi-acp runs pi with its own environment, and pi's
  bash tool gets it whole: `ATTN_TERMINAL_ID=chat/<session>`, the instance's
  routing and attn's folder on `PATH`, and no `ATTN_AGENT_CREDENTIAL`
  `[0.0.35, pi 1.3.0]`. `attn presence` there prints
  `running inside attn (session <id>)`, so the chat reaches attn through
  the `attn` command as its session (run in the live pi process's
  environment with `HOME` as attn gave it, since the test wrapper moved it).
- **Models and efforts:** signed in, `session/new` answers a config option
  `model` of category `model`, every model pi lists for the signed-in
  provider as `openai/<model>` (50, on `openai/gpt-5.5`), and
  `thought_level` of category `thought_level` (`off`, `low`, `medium`,
  `high`, `xhigh`, on `medium`), so a chat picks both. It also answers
  `models` and `modes` with the same choices, which attn does not read
  `[0.0.36, pi 1.3.0]`.
- **Efforts per model:** `thought_level` offers the current model's levels
  alone, and pi-acp states no other model's: pi has them (`reasoning` and
  `thinkingLevelMap` in its RPC `get_available_models`), and pi-acp drops
  them (`getModelState`) `[0.0.36, pi 1.3.0]`. After a model
  switch, pi-acp asks pi `get_available_thinking_levels`, and pi clamps the
  previous level to the new model's. attn's probe sets its session to each
  model in turn and reads `thought_level` from each answer
  (`EffortsBySwitching`): 188 models offered 24 sets, the switches took
  684 ms on 2026-12-16 `[0.0.36, pi 1.3.0]`, and `~/.pi/agent/settings.json`
  stayed unchanged.
- **Models the account cannot run:** the list is pi's catalog, not the
  account's. With a ChatGPT sign-in, OpenAI refuses pi's own default
  `openai/gpt-5.5` (`model_not_found`), and pi-acp fails that turn's
  `session/prompt` with `-32603` and OpenAI's message, so the chat shows a
  failed run that says why `[0.0.36, pi 1.3.0]`. `openai/gpt-6.2-sol` runs.
- **Startup notice:** right after its answer to `session/new`, pi-acp sends
  pi's version and any update it offers (`New version available: …`) as an
  agent message, with no prompt open, and the same text as
  `_meta.piAcp.startupInfo` on that answer; `session/load` answers it null and
  sends none `[0.0.35, pi 1.3.0]`; the notice and its `_meta` on
  `session/new` are unchanged `[0.0.36]`. attn can read
  the message after its first prompt, so it drops the message that matches
  the text (`StartupMeta`) rather than show it in front of that answer.
- **Sign-in:** with no pi sign-in, `session/new` fails `-32000
  Authentication required` `[0.0.35]`, which the chat shows as a failed
  end of its first run. `initialize` lists `pi_terminal_login` of type
  `terminal` with args `--terminal-login`, which attn runs as
  `pi-acp --terminal-login` in a terminal `[0.0.36]`.
- **No sign-out:** pi-acp has no logout flag, and pi signs out only with
  `/logout` inside its own TUI `[0.0.36, pi 1.3.0]` (pi-acp's `dist/index.js`
  and a probe on 2026-12-10),
  so attn hides Sign out for it.
- **Download:** pi-acp ships on npm only and runs `pi` from `PATH`, so attn
  installs `pi-acp` 0.0.36 with `@earendil-works/pi-coding-agent` 1.3.0
  into its own folder.
- **Skills:** pi reads `~/.agents/skills` and `~/.pi/agent/skills`
  (pi 1.3.0 source).
