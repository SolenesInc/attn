# Harness contract

Every coding agent harness sits behind the Go contract in `internal/harness/`
(`Harness`, `Facts`, `Conversation`, `ConversationStore`, `Events`, `Host`,
shared optional parts
`OneShot`/`Trust`/`Transcript`/`FolderTrustReader`/`CallerResolver`/`Chat`/
`ServerChat`/`Accounts`, and `internal/harness/appserver` for `attn-app-server-v2`) and
the pushed wire catalog (`harness_catalog` / `harness_logo`). Adapters live
under `internal/harness/internal/{claude,codex,sigma,plugin}`; only `builtin`
and `conformance` may import them.

## Leak policy

Generic daemon, session monitor, PTY, CLI and app code must not branch on a
harness id or assume single-harness behavior.

- **Approved leaks:**
  - **Leak 1:** single-implementer optional Go interfaces asserted via
    `harness.As[T]`, restricted to the caller files listed in
    `scripts/harnesslint/allow.txt`.
  - **Leak 2:** harness-specific surfaces isolated in their own adapter,
    command, UI, or pricing paths (shared Codex updates/restarts, session
    instructions, Claude mod outpost reach routing, `codex-auto-review` billing
    alias).
- **Mechanical checks (`make lint-harness`):** `scripts/harnesslint` enforces
  harness literals, adapter imports, `harness.Host` names and Leak 1
  `harness.As[T]` callers against `scripts/harnesslint/allow.txt` and
  `scripts/harnesslint/violations.txt` (shrinking debt only, never add).
- **User approval required:** never add a new entry to `allow.txt`, a new
  single-implementer optional interface, or a new single-implementer field on
  shared contract structs without explicit user approval.
- **Approved single-implementer struct fields** (not enforced by `allow.txt`,
  checked by `.agents/skills/verify-harness`):
  - `TurnEvent.Stop.{Left,Yielded}` (Claude's stops)
  - `Events.Named` (shared Codex rename)
  - `Outcome.{Held,Stopped}`, `Input.Ring`, `Events.{Settled,Returned,Reach}`
    (Claude mod)
  - `Custody.Uncertain`, `LaunchRequest.Note` (plugin RPC)
  - `TerminalEvent.{Handed,Working,Restarting}` (shared Codex)
- **Not leaks:** `Facts` fields (every adapter states all of them), CLI hook
  adapters in `cli/attn/src/hooks/{claude,codex}.rs`, and `pty-host` title
  parsers selected via spawn `TitleKind`.

## Adding a harness

Prefer a plugin (`driver.register`, see
[Writing a harness plugin](../guide/reference/writing-harness-plugins.md))
unless the harness must ship built-in. For a built-in adapter:

1. Implement the contract under `internal/harness/internal/<name>/`, with an
   embedded SVG `Logo`.
   - Server-backed: bind `attn-app-server-v2` via `internal/harness/appserver`
     and give `ProviderLogos` for the providers its server lists. Embed
     `appserver.Chats`, which answers `Chat` and `ServerChat` for the chats on
     those servers.
   - Answers through one account: state it as `Facts.Provider`, under the id a
     chat harness's server lists it by.

   Marks more than one harness draws live in
   `internal/harness/internal/marks`.

   A harness whose sessions are chats states `Facts.Chat` and implements
   `harness.Chat`. Its `Launch` starts the conversation on its server or in
   the harness host and returns no command, and it must state
   `Recovery: ByServer` and `ConversationIsSession`, which the conformance
   suite checks. A chat's monitor is keyed on its `ServerTerminal`, or on
   `chat/<session>` when it states none.

   A coding harness that speaks ACP needs no adapter: add its harness
   definition to `internal/harness/internal/acpdef`, and the ACP adapter in
   `internal/harness/internal/acp` runs it. Each session call names attn's
   MCP server over HTTP, with a credential for that chat alone, when the agent
   states `mcpCapabilities.http`, and appends attn's launch instructions as
   `systemPrompt` when it states `sessionCapabilities.systemPrompt`. An agent that states neither starts
   without them, and the daemon log says so.
   The adapter lists the agent's
   models and efforts from its config options of category `model` and
   `thought_level`, so an agent that offers neither has no model choice.
2. Register in `internal/harness/builtin/builtin.go` (`All`), its
   facts in `internal/harness/builtinfacts`, and add `<name>` to
   `builtinHarnessIDs` in `scripts/harnesslint/main.go`.
3. If hook-based, add `cli/attn/src/hooks/<name>.rs` emitting existing neutral
   evidence messages.
4. Add a fake in `internal/fakeagent/` and a conformance row in
   `internal/daemon/harness_conformance_wire_test.go`.
5. Run `make generate-types` (updates `docs/guide/reference/harnesses.md` via
   `scripts/harnessdoc`).
6. Record probed external behavior in `docs/internal/harnesses/<name>.md` and
   link it from `docs/internal/harnesses.md`.
7. Run `make lint-harness`, `make check-types`, conformance wire tests and the
   `verify-harness` skill.
