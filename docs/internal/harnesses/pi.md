# Pi

Pi runs in a chat, behind `chat_agents_enabled`. Rules for adding
claims: [Harness behavior](../harnesses.md).

## Chat

Runs `pi-acp` over stdio (versions are `pi-acp`'s; `pi-acp` runs `pi` over
pi's own RPC; attn-side config lives in
`rust/attn-adapters/src/chatdef.rs`). Live turn measured: yes,
two turns signed in to OpenAI with a ChatGPT account, on 2026-12-16
`[0.0.36, pi 1.3.0]`.

- **attn's extension:** pi-acp states `mcpCapabilities.http` false and drops a
  session's `mcpServers` (`dist/index.js`) `[0.0.36]`, so attn names none.
  Instead `PI_ACP_PI_COMMAND` names attn's `pi/launch.sh` in the data folder,
  which runs the user's own command (default `pi`) with pi-acp's arguments and
  `-e pi/attn.mjs`. The extension registers attn's server with
  `pi.registerMcpServer` as `codemode`, so pi calls attn's tools from its
  `codemode` tool and lists the server in its `mcp_servers` section. `say`
  alone is `direct`, a tool beside pi's own: pi-acp reports a `codemode` call
  and, within it, each call it makes, so a `say` from a script left the script's
  line in the chat. Run on 2026-12-27 with a scripted model
  `[0.0.36, pi 1.3.0]`.
- **The credential:** pi-acp passes its environment to pi. The extension reads
  `ATTN_PI_LAUNCH` and `ATTN_AGENT_CREDENTIAL` and deletes both as it loads,
  before the user's extensions load and before a shell runs. pi loads
  `-e` extensions first `[pi 1.3.0]`. The user's extensions run in the same
  process and can still read it, for example with `pi.getMcpServers()`. Pi's
  `/reload` loads the file again in the same process, so the extension keeps
  what it read on `globalThis`.
- **Instructions:** pi-acp states no `sessionCapabilities.systemPrompt`
  `[0.0.36]`. The extension adds attn's launch instructions, with the map, to
  the end of pi's system prompt on every run. It does not use
  `--append-system-prompt`, which replaces the user's `APPEND_SYSTEM.md`
  (`resource-loader.js`) `[pi 1.3.0]`. A new pi process reads new
  instructions, so attn stores which ones each agent started with
  (`agentState.Launched`) and restarts an idle chat's agent when they change.
- **No access, no run:** a server named `attn` in the user's `mcp.json`, even a
  disabled one, wins over a registered one `[pi 1.3.0]`. The built-in MCP or
  codemode extension can be off or replaced, and `autoEnableCodemode: false`
  leaves out `codemode`. An extension whose `before_agent_start` returns a `systemPrompt`
  without the one it was given drops attn's instructions. In each case attn's
  extension ends the run before a model request, writes why to stderr and
  shuts pi down. pi-acp adds stderr to its `session/prompt` error,
  so the chat shows the reason, and starts a new pi for the next prompt, which
  reads the changed configuration. A pi without `registerMcpServer` exits as it
  loads the extension, and pi-acp reports that.
- **A user extension that returns `systemPrompt`:** pi then sends that text and
  no sections, and built-in MCP writes `mcp_servers` only after the user's
  extensions run `[pi 1.3.0]`. So attn's extension first writes an
  `mcp_servers` section that names attn's server without its description, for
  the returned text to carry. Built-in MCP replaces it with the full list, and
  attn's extension takes only a line with the description as proof that pi
  loaded the server.
- **Steering:** `_session/steering` behaves as
  [codex-acp's](codex.md#turns-and-sign-in) does. pi-acp answers
  `injected` once pi has queued the steer, pi reads its queue between two
  steps, and a cancel drops what it has not read. pi-acp does not say when pi
  read one, so after a stop attn puts every steer of the stopped run in front
  of the next prompt (`StopDropsSteers`), and pi can get one twice. Measured
  on 2026-12-22 against a scripted OpenAI server `[0.0.36, pi 1.3.0]`.
- **Going back:** pi-acp has no cut and no copy, so attn shortens pi's session
  file while no agent runs. `~/.pi/pi-acp/session-map.json`, in the home folder
  even when `PI_CODING_AGENT_DIR` moves the sessions, names the file. Each line
  has an `id`, and pi reads a file that ends after any of them as a session
  that ended there. attn first copies the file beside itself as
  `<file>.attn-kept-<random>`, which pi does not list because it reads only
  `.jsonl`, and Bring back swaps the two, so both keep one session id. pi-acp
  has `session/load` and no `session/resume`. The next turn read 98.6% of its
  input from the cache, and 99.7% after Bring back. Live turns on 2026-12-27
  `[0.0.36, pi 1.3.0]`.
- **A summary of the turns that leave:** asked as [Codex](codex.md) is. One took
  4.8 s and read 95.6% of its input from the cache. Given a rule to run a
  command before each handover note, Pi ran none. Live turns on 2026-12-27
  `[0.0.36, pi 1.3.0]`.
- **Compaction:** pi-acp sends no `compaction_update`. Its automatic
  compaction is only two `agent_message_chunk` texts, and a manual one
  sends nothing (`dist/index.js`) `[0.0.36]`. So attn logs no notice for
  Pi's own compactions. attn's instructions are in the system prompt, which
  pi sends whole after a compaction.
- **The `attn` command:** pi's bash tool gets `ATTN_TERMINAL_ID=chat/<session>`,
  the instance's routing and attn's folder on `PATH`, and no
  `ATTN_AGENT_CREDENTIAL` `[0.0.36, pi 1.3.0]`, so `attn presence` there prints
  `running inside attn (session <id>)`.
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
  (pi 1.3.0 source) and names each skill's command `skill:<name>`
  (`agent-session.js`), which pi-acp passes on unchanged
  (`toAvailableCommands`) `[0.0.36, pi 1.3.0]`. The person's prompt templates
  and extension commands have no prefix.
