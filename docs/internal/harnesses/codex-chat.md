# Codex chat over ACP

The `codex-chat` harness runs `codex-acp` (npm
`@agentclientprotocol/codex-acp`), which speaks ACP over stdio and starts a
Codex app server of its own. The ACP adapter is the one
[Claude chat](claude-chat.md) uses. This file lists where Codex differs.
Rules for adding claims: [Harness behavior](../harnesses.md). Versions are the
package's. The journals behind each claim are on spike seed `s-0f85xz`, and
`internal/fakeagent/codex-acp.journal` holds the lines the fake plays.

## Handshake and sessions

- **Capabilities:** `initialize` answers `loadSession: true`, the session
  methods `resume`, `list`, `close`, `delete` and `fork`, and
  `sessionCapabilities` `options`, `title`, `additionalDirectories` and
  `systemPrompt`, MCP over `http` and `acp` but not `sse`,
  `_meta.steering.supported`, and the auth methods `api-key` and `chat-gpt`
  `[2.13.0]`. attn sends its MCP server and `systemPrompt` mode `append` as
  it does to Claude. Whether Codex honors either was not measured.
- **Before its session:** `session/new` sends `_auth/status_update` and
  `auth/status_update` before its answer, and its answer carries `models` and
  `configOptions` (`model`, `reasoning_effort`, `fast-mode`, `mode`,
  `collaboration_mode`) `[2.13.0]`. attn reads `model`, of category `model`,
  and `reasoning_effort`, of category `thought_level`, with `low`, `medium`,
  `high`, `xhigh`, `max` and `ultra`, as it reads Claude's.
- **Resume:** attn sends `session/resume`, because Codex states it. Its
  answer was not measured. `session/load` replays the user's messages, and
  after its answer sends an `agent_message_chunk` that warns the session was
  recorded on another model, then a `session_info_update` with
  `_meta.codex.threadStatus` `idle` `[2.13.0]`. attn takes Codex to start
  no work of its own, so it opens no run for what Codex sends with no prompt
  open and drops such a warning. Whether Codex runs a turn by itself, as
  Claude does after a background command, and whether resume sends the
  warning, are not measured.

## One conversation, one app server

- **Shared Codex home:** `codex-acp` starts its own Codex app server over the
  same `CODEX_HOME` as terminal Codex, so a chat's thread is a conversation
  terminal Codex can resume, and a thread loaded in two app servers is written
  by both `[2.13.0]` (plot `s-02kyhc` F15). A `/resume` typed in a running
  terminal Codex loads the thread in that Codex's app server before attn hears
  of it.

## Turns and sign-in

- **Signed out:** a prompt gets `session_info_update` with
  `_meta.codex.threadStatus` `active`, then `systemError`, then error -32000
  `Authentication required` `[2.13.0]`. The chat shows a failed run with
  that message. An `auth.json` written from a test account's access token
  signs `codex-acp` in, and every turn then fails with 401
  `rejected_by_access_enforcement` `[2.13.0]`.
- **No login of its own:** `initialize` lists `api-key` and `chat-gpt`,
  neither of type `terminal`, even when the client states `auth.terminal`;
  with no Codex sign-in, `session/new` answers -32000 `Authentication
  required` `[2.13.0]` (probe on 2026-12-08 with an empty `HOME`). attn
  signs Codex chat in with Codex's own `codex login --device-auth` in a
  terminal, as the `codex` harness resolves its executable, because the
  sign-in lands in the `CODEX_HOME` both share. It signs out the same way,
  with `codex logout` `[codex 0.172.0]` (probe on 2026-12-10).
- **Download:** codex-acp ships on npm only, with no archive in the ACP
  registry, and runs the `codex` it finds through `CODEX_PATH` or `PATH`;
  its package depends on `@openai/codex` `^0.172.0` `[2.13.0]`. attn installs
  both into its own folder with npm and puts their `.bin` first on PATH.
- **Not measured:** how a turn ends, a cancel, a second prompt during a turn,
  usage and cost, MCP, launch instructions, permission options, and kills in a
  turn. `test-accounts` holds no Codex sign-in (plot `s-02kyhc` F28).
- **Idle cost:** two processes, 259 MB, and 590 ms of CPU in 20 idle seconds
  while signed out `[2.13.0]`. No journal shows how Codex marks a command it
  leaves running, so attn cannot tell an idle agent from one whose command
  still runs, and keeps the agent while the chat is open.
