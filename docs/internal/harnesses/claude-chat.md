# Claude chat over ACP

The `claude-chat` harness runs `claude-agent-acp` (npm
`@agentclientprotocol/claude-agent-acp`), which speaks ACP over stdio and runs
Claude Code through the Claude Agent SDK. Rules for adding claims:
[Harness behavior](../harnesses.md). Versions are the package's.

## Handshake and sessions

- **Capabilities:** `initialize` answers `loadSession: true`, the
  `session/resume` method, `_meta.claudeCode.promptQueueing` and the
  `_session/steering` request `[0.115.1]` (`dist/v1/acp-agent.js`). attn uses
  `session/new`, `session/resume`, `session/load`, `session/prompt` and
  `session/cancel`, and none of the extensions.
- **Resume:** in a new process, `session/resume` replays nothing and the
  next prompt knows the history `[0.115.1]`. Probe on 2026-12-08 (spike
  `s-0f85xz`): from spawn to the answer to `initialize` took 431 ms, and
  `session/resume` answered 614 ms later. `session/load` replays each
  message whole, with the live `messageId` and `toolCallId`, before it
  answers, and took 1.14 s `[0.115.1]`.
- **Survives a daemon restart:** the agent runs in the harness host, so a
  daemon restart leaves it and its conversation running. Probe on 2026-12-08:
  after `attn daemon stop` and `ensure`, a prompt asking for the last word the
  chat replied with got that word `[0.115.1]`.

## attn's tools and instructions

- **Capabilities:** `initialize` states `mcpCapabilities` `http`, `sse` and
  `acp`, and `sessionCapabilities.systemPrompt` with only an `override`
  mode listed `[0.115.1]`.
- **Takes both in each session call:** attn names its `/mcp` as the HTTP
  server `attn` with an `Authorization` header, and appends its launch
  instructions with `systemPrompt` mode `append`. Probe on 2026-12-08: the
  first turn called `attn_record` and the call acted as the chat's session,
  and a later turn answered a question that only the launch instructions
  answer `[0.115.1]`.
- **Keeps neither across processes:** `session/resume` and `session/load`
  build the session's MCP servers and system prompt from that call alone
  (`getOrCreateSession` in `dist/v1/acp-agent.js`), so an agent started again
  for a chat gets both again `[0.115.1]`.

## Work it starts by itself

- **Own turns:** after a background command ends, Claude runs a turn of its
  own. It arrives as updates with no `session/prompt` open, and ends with a
  `usage_update` that carries a `cost` and whose
  `_meta."_claude/origin".kind` is `task-notification`. A prompt's turn ends
  with the same line and kind `human` `[0.115.1]` (measured on 2026-12-08,
  F20 on plot `s-02kyhc`). A turn a scheduler fire starts, such as
  ScheduleWakeup, a dynamic `/loop` or cron, ends with that line with no
  `_meta`, and a `usage_update` amid a turn carries no `cost`
  (`dist/v1/acp-agent.js`, the result's usage) `[0.115.1]`. attn shows that
  work as a run of its own, ends it at the `usage_update` that carries a
  `cost` whatever its origin, and holds input until it ends.
- **After a stop:** until the next prompt, Claude starts no turn of its own
  and drops what the stopped work still makes, but a background subagent's
  calls that the stop left open can still get a `tool_call_update` after the
  cancelled answer (`dist/v1/acp-agent.js`, `startAutonomousCycle` and
  `closeStoppedSubagentToolCalls`) `[0.115.1]`. attn sets those calls, and
  opens no run for anything Claude sends before the next prompt.
- **Stopping it:** `session/cancel` interrupts that work too, and the cycle
  still ends at its result with the same `usage_update`
  (`dist/v1/acp-agent.js`, `cancelTurns` and the result's usage) `[0.115.1]`.
  attn ends the run as interrupted.
- **Background commands:** the `tool_call_update` of a Bash call that went to
  the background carries `_meta.claudeCode.toolResponse.backgroundTaskId`
  (spike journal `claude-bg`) `[0.115.1]`. Only a client that declares the
  AIR `asyncTasks` capability hears when the task ends
  (`dist/async-tasks.js`), and declaring it also changes how the agent
  reports its own turns and stops workflows on cancel `[0.115.1]`. attn
  declares none, so it keeps an agent that left a command running until the
  chat closes or the agent ends.

## Usage, titles and calls

- **Cost:** the `cost` in a `usage_update` is the conversation's cost so far,
  not the turn's, as ACP defines it. It grows across turns and across a resume
  in a new process. In the spike's journals (`internal/acp/testdata`),
  `claude-a` reported 0.00202 USD after its first turn and 0.00223 after a
  second turn of 4 output tokens. `claude-resume`, the same conversation
  resumed in a new process, reported 0.00254 after its one turn `[0.115.1]`.
  A cancelled turn and work Claude starts by itself also add to it, with no
  tokens in a prompt answer.
- **Tokens and model:** the answer to `session/prompt` carries the turn's
  tokens, with cache writes not split by how long they last. The
  `usage_update` before it names the model in `_meta."_claude/model"`
  (`claude-haiku-5-5`) `[0.115.1]`.
- **Title:** during the first turn, a `session_info_update` carries a title
  Claude made, such as "Ls and note.txt file" `[0.115.1]`. attn titles a chat
  from its first prompt instead, as it does any session.
- **Calls:** a call opens with `rawInput: {}`, and a later
  `tool_call_update` carries the input and `locations`. Write is
  `kind: "edit"` with `rawInput.file_path`, and Bash is `kind: "execute"`
  with `rawInput.command` and its output in a `console` block `[0.115.1]`.

## Permissions

- **Allow once:** attn answers each `session/request_permission` at once with
  the allow-once option. An allow-always answer writes allow rules for
  WebFetch domains and Skills into the project's `.claude/settings.local.json`
  (`dist/permissions/effects.js`), and leaving plan mode with allow-always
  clears the context or moves the session to auto or bypass mode
  (`dist/permissions/options/tools.js`) `[0.115.1]`. Leaving plan mode always
  offers an allow-once option, "Yes, manually approve edits" `[0.115.1]`.

## Model and sign-in

- **Starting model:** a session starts on `ANTHROPIC_MODEL` if set, else
  `model` in Claude Code's settings, else Claude Code's default `[0.115.1]`
  (`dist/session-model.js`).
- **Models and efforts:** `session/new`, `session/resume` and
  `session/set_config_option` answer with the session's `configOptions`:
  `model`, of category `model`, with `default` ("Default (recommended)"),
  `sonnet`, `fable`, `opus` and `haiku`, and `effort`, of category
  `thought_level`, with `default`, `low`, `medium`, `high`, `xhigh` and
  `max` `[0.115.1]`. Probe on 2026-12-08 on a signed-in test account, with
  no turn: `initialize` took 0.4 s and `session/new` 0.7 s, `session/new`
  wrote no transcript, and the efforts were the same after switching to
  `haiku` and to `opus`. attn lists the harness's models from a
  `session/new` in a scratch folder, and sends the model the person picks,
  then the effort, with `session/set_config_option` before the chat's next
  prompt.
- **Sign-in and transcripts:** it reads `CLAUDE_CONFIG_DIR` and
  `ANTHROPIC_CONFIG_DIR` as Claude Code does. Probe on 2026-12-08: with both
  pointing at a tool home signed in to a test account and
  `ANTHROPIC_MODEL=haiku`, three turns answered, and their transcripts under
  `$CLAUDE_CONFIG_DIR/projects` name `claude-haiku-5-5` `[0.115.1]`. A
  second probe set no `ANTHROPIC_MODEL`: a chat started from the launcher
  on "Default (recommended)", Haiku picked before its first turn, and that
  turn's transcript names `claude-haiku-5-5` `[0.115.1]`.
- **Who is signed in:** around its answer to `session/new` it sends
  `auth/status_update` with `state` `authenticated` and the account as
  `{label: "Claude subscription", active: true}`, or `unauthenticated`
  with no account, and still answers the session `[0.115.1]` (probe on
  2026-12-08, signed in to a test account and signed out). It usually comes
  before the answer, and once in three probes started together on a fresh
  config folder it came 327 ms after it `[0.115.1]` (probe on 2026-12-09), so
  attn's sign-in check reads on past the answer until it comes.
- **Its own login:** `initialize` lists no auth method unless the client
  states `auth.terminal`. With it, it lists two of type `terminal`:
  `claude-ai-login` ("Claude Subscription", args
  `--cli auth login --claudeai`) and `console-login` (args
  `--cli auth login --console`) `[0.115.1]`. attn runs the first as
  `claude-agent-acp` with those args in a terminal on the chat's machine.
- **Its own logout:** `claude-agent-acp --cli auth logout` signs out and
  exits 0, also when no one was signed in `[0.115.1]` (probe on 2026-12-10
  with an empty `HOME`); attn runs it in a terminal as it runs the login.
- **Download:** the ACP registry's claude-acp 0.115.1 archive for
  linux-x64 is 246,186,474 bytes and holds `claude-agent-acp` with the
  Claude Code 2.1.337 it runs, `claude`; its sha256 matches the registry's,
  and run alone from it, `--cli auth status` and `initialize` answer as the
  npm package does `[0.115.1]` (probe on 2026-12-09 with an empty `HOME`).
