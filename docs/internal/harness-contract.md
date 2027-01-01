# Harness contract

Every harness sits behind `rust/attn-harness` and the pushed wire catalog
(`harness_catalog` / `harness_logo`). The terminal adapters live in
`rust/attn-adapters/src/{claude,codex,opencode,plugin}`, and `chatdef.rs` there
defines the chat harnesses. Chat harnesses run on `rust/attn-chats/src/chat`,
with one chat mapper per protocol behind `chat::Mapper`: `acp` for ACP
harnesses, `streamjson` for Claude Code's stream-json through the Claude Agent
SDK port (`rust/attn-claude-sdk`), and `attnx` for `attnx serve`, whose
messages are defined in `crates/attnx-protocol/src/wire.rs` of
SolenesInc/attnx. Code holding a session resolves its adapter by harness and
kind; sessionless code names the kind or walks every adapter.

## Leak policy

Generic daemon, session monitor, PTY, CLI, and app code must not branch on a
harness id or assume single-harness behavior. Nor may it reach into adapter
code: the daemon asks the harness through `Adapter`. `make lint-harness`
checks harness ids in `rust/`, `pty-host/`, `native/`, `cli/` and `mobile/`.
Clippy refuses a read of what an agent passed to a call (`CallInput`) outside
`rust/attn-chats`. Review holds what names no harness. The SDK port is Claude
adapter code: the stream-json mapper and the Claude adapter's headless paths use
it.

- **Approved leaks:**
  - **Leak 1:** the optional parts of `Adapter` that one harness implements:
    `keeper`, `spare_starter`, `screen_reader`, `renamer`, `runs` and
    `channel`. A new caller of one needs the user's approval.
  - **Leak 2:** harness-specific surfaces isolated in their own adapter,
    command, UI, or pricing paths (shared Codex updates/restarts, session
    instructions, Claude mod outpost reach routing, `codex-auto-review` billing
    alias).
- **User approval required:** never add a new entry to
  `scripts/harnesslint/allow.txt`, a new single-implementer optional part,
  or a new single-implementer field on shared contract structs without explicit user approval. Never add lines to
  `scripts/harnesslint/violations.txt` (shrinking debt only).
- **Approved single-implementer parts** (checked by
  `.agents/skills/verify-harness`):
  - `Accounts::check_key` (attn checks an Attnx key before saving it)
  - `TurnEvent.Stop.{Left,Yielded}` (Claude's stops)
  - `Outcome.Held`, `Events.{Returned,Reach}` (Claude mod)
  - `Events::model_called` (attnx, the one harness that reports its model calls)
  - `Events::ended` (attnx, the one harness that archives agents it started)
  - `Custody.Uncertain`, `LaunchRequest.Note` (plugin RPC)
  - `TerminalEvent.{Handed,Working,Restarting}` (shared Codex)
  - `Failure.no_model` (attnx, the one harness whose connections gate fills it)
  - `chat::Mapper::act_on_call`, `ChatCallRow.can` and `ChatBackgroundTask.can` (attnx, the one harness that lets
    attn stop one program or move it to the background)
- **Not leaks:** `AdapterFacts` fields (every adapter states all of them), CLI
  hook adapters in `cli/attn/src/hooks/{claude,codex}.rs`, and `pty-host` title
  parsers selected via spawn `TitleKind`.

## Failures

A chat run that ends without success carries a *chat failure*, `Failure` in
`rust/attn-harness/src/chatlog/failure.rs`. The log stores its kind, the raw
details, the model by the id the chat chose it by, and the limit with its reset
time. `FailureKind::sentence` and `FailureKind::steps` fill the wire fields
(`ChatFailure.text`, `ChatFailure.steps`). The desktop app words each kind
itself in `native/crates/attn-app/src/chat/failure.rs`, and the phone app does
the same in `mobile/core/src/chat/failure.ts`.

- The chat mapper names the kind, from what its protocol states: an error code,
  a stop reason, an HTTP status. It never reads the kind from the words of a
  message. A failure that the protocol gives no code for is `unknown`.
- Generic code and the screens act on the kind and never on the harness. For a
  kind they do not know, both apps say "Something went wrong" with the details
  folded.
- Failure sentences are generic and never name a provider, account, or agent.
- The daemon alone decides whether a chat stands on a failure, and sends its
  kind as `Session.failure` (and a failed model, harness, effort, or mode pick
  as `Session.pick_failure` and `ChatState.pick_failure`, independent of run
  failures). Starting a run or dismissing clears `Session.failure`. A
  successful `/compact` clears only `context_full`. A failed `/compact` stands
  as `Session.failure` only when its kind has its own fix
  (`FailureKind::has_own_fix`), and otherwise logs a `compaction_failed` notice
  without changing `Session.failure`. A different newer pick or dismissing with
  target `"pick"` clears `pick_failure`. Clients show these fields and never
  work them out from the chat's rows.
- When a run fails or is stopped, a person's unread messages leave the chat
  and go back into its stored draft. When a go-back fails, messages queued
  behind it return to the stored draft while the go-back's own message returns
  to its sending client via `notice.withdrawn` on `stay/<id>`. On failure, any
  queued `/compact` is dropped with a `compaction_failed` notice. Messages
  from bots, agents, and attn stay waiting behind a failure and go out with
  the next message, `chat_continue`, or a successful `/compact`. Dismissing
  the failure sends nothing. After a failed start, only `chat_continue` sends
  again what else that start was for, ahead of what waits, excluding rings
  (the inbox gets a ring back and rings again).
- While a harness asks its model again on its own, the mapper shows a notice
  and does not end the run.

| Kind | When |
|---|---|
| `signed_out` | There is no sign-in or API key, the sign-in ended, or the harness says only that authentication failed, as Claude Code does for a refused key |
| `key_refused` | The harness says that the provider refused the key |
| `no_credit` | The account has no credit left |
| `rate_limited` | A usage limit, with its reset time when known |
| `overloaded` | The provider cannot serve the call now |
| `model_not_offered` | The provider does not offer the model |
| `context_full` | The conversation is too long for the model |
| `agent_exited` | The program ended during the run |
| `agent_silent` | The program runs and says nothing |
| `not_started` | The program did not start |
| `attn_failed` | attn could not go on with the chat |
| `storage_failed` | attn could not read or write the chat log |
| `switch_failed` | A model, effort, or cross-harness switch failed after being accepted (`pick_failure`) |
| `mode_failed` | A permission mode change failed after being accepted (`pick_failure`) |
| `unknown` | Nothing above |

An agent that owes attn an answer has a deadline, kept in the head of the chat
log as the time it was asked, so a restart does not start it again:

- `Handler::has_to_answer` (ACP) and the mappers of the other protocols name
  the requests that need no model: to open a session, to set an option, to stop
  a run. A prompt has no deadline, because a healthy run can take hours. Name
  one that comes before the session is open with `Asked::to_open`: it has more
  time, because an agent can wait there for the user's own MCP servers.
- `rust/attn-chats/src/chat/deadlines.rs` holds the times and their receipts.
  An agent that lets one pass is ended, and its run ends as `agent_silent`.

A new kind goes in `FailureKind`, in `ChatFailureKind` of `main.tsp` and in
`HomeGatewayChatFailureKind` of `home_gateway.tsp`.

## Adding a harness

Prefer a plugin (`driver.register`; see
[Writing a harness plugin](../guide/reference/writing-harness-plugins.md))
unless the harness must ship built-in. For a built-in harness:

1. Implement the contract under `rust/attn-adapters/src/<name>/`. For a chat
   harness, add its `Definition` in `rust/attn-adapters/src/chatdef.rs`
   instead. The definition names its `Protocol`, and `chat_adapter` in
   `rust/attn-chats/src/builtin.rs` runs it through that protocol's chat
   mapper. A new chat harness speaks `Acp` and names its `efforts` source.
   `StreamJson` is Claude Code's alone, and `AttnxServe` is attnx's. Read
   `rust/attn-harness/src/harness.rs` for `Harness`, `Adapter`,
   `ChatAdapter`, `Provider`, and `Options` flags (`model_efforts`,
   `auto_approve_unreviewed`, `auto_approve`).
2. Register in `rust/attn-chats/src/builtin.rs` (`all`),
   `rust/attn-adapters/src/builtinfacts.rs`, and in Go in
   `internal/harness/builtinfacts` or, for a chat harness, in the
   `Definitions` of `internal/harness/internal/chatdef`. From the Go ones
   `make generate-types` writes the harness names of the CLI and the apps.
3. If hook-based, add `cli/attn/src/hooks/<name>.rs` emitting existing neutral
   evidence messages.
4. Add a fake in `internal/fakeagent/` and tests of the adapter in
   `rust/attn-adapters/tests/`.
5. Run `make generate-types` and `make harness-table`, which writes the table
   in `docs/guide/reference/harnesses.md`.
6. Record probed external behavior in `docs/internal/harnesses/<name>.md`, laid
   out as `docs/internal/harnesses.md` says, and link it from there.
7. Run `make lint-harness`, `make check-types`, the adapter's tests, and the
   `verify-harness` skill.
