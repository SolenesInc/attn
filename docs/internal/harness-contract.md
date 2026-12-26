# Harness contract

The Go paths below name what the running code in `rust/attn-harness`,
`rust/attn-adapters`, `rust/attn-chats` and `rust/attn-claude-sdk` was
converted from. A change to the contract changes both.

Every harness sits behind `internal/harness/` and the pushed wire catalog
(`harness_catalog` / `harness_logo`). Adapters live under
`internal/harness/internal/{claude,codex,opencode,chat,acp,streamjson,attnx,chatdef,plugin}`
(shared marks live in `internal/harness/internal/marks`). Chat harnesses run
on the shared `chat` package, with one chat mapper per protocol behind
`chat.Mapper`: `acp` for ACP harnesses, `streamjson` for Claude Code's
stream-json through the Claude Agent SDK port (`internal/claudesdk`), and
`attnx` for `attnx serve`, whose messages are defined in
`crates/attnx-protocol/src/wire.rs` of SolenesInc/attnx. Code holding a
session resolves its adapter by harness and kind; sessionless code names the
kind or walks every adapter.

## Leak policy

Generic daemon, session monitor, PTY, CLI, and app code must not branch on a
harness id or assume single-harness behavior (`make lint-harness`,
`make lint-harness-apps`). Nor may it import or reach into adapter code:
`make lint-harness` treats `internal/harness/internal/` and
`internal/claudesdk/` as adapter roots, which only the importers
`adapterImporters` names in `scripts/harnesslint/main.go` may use. The SDK
port is Claude adapter code: the stream-json mapper, the Claude adapter's
headless paths and `cmd/attnd/vision_check.go` use it, and
`internal/sdkparity` tests it.

- **Approved leaks:**
  - **Leak 1:** single-implementer optional Go interfaces asserted via
    `harness.As[T]`, restricted to the caller files in
    `scripts/harnesslint/allow.txt`.
  - **Leak 2:** harness-specific surfaces isolated in their own adapter,
    command, UI, or pricing paths (shared Codex updates/restarts, session
    instructions, Claude mod outpost reach routing, `codex-auto-review` billing
    alias).
- **User approval required:** never add a new entry to `allow.txt`, a new
  single-implementer optional interface, or a new single-implementer field on
  shared contract structs without explicit user approval. Never add lines to
  `scripts/harnesslint/violations.txt` (shrinking debt only).
- **Approved single-implementer struct fields** (checked by
  `.agents/skills/verify-harness`):
  - `TurnEvent.Stop.{Left,Yielded}` (Claude's stops)
  - `Outcome.Held`, `Events.{Returned,Reach}` (Claude mod)
  - `Events.ModelCalled` (attnx, the one harness that reports its model calls)
  - `Custody.Uncertain`, `LaunchRequest.Note` (plugin RPC)
  - `TerminalEvent.{Handed,Working,Restarting}` (shared Codex)
- **Not leaks:** `AdapterFacts` fields (every adapter states all of them), CLI
  hook adapters in `cli/attn/src/hooks/{claude,codex}.rs`, and `pty-host` title
  parsers selected via spawn `TitleKind`.

## Adding a harness

Prefer a plugin (`driver.register`; see
[Writing a harness plugin](../guide/reference/writing-harness-plugins.md))
unless the harness must ship built-in. For a built-in harness:

1. Implement the contract under `internal/harness/internal/<name>/`. For a
   chat harness, add its `chatdef.Definition` in
   `internal/harness/internal/chatdef` instead. The definition names its
   `Protocol`, and `chatAdapters` in `internal/harness/builtin/builtin.go`
   runs it through that protocol's chat mapper. A new chat
   harness speaks `ACP` and names its `Efforts` source. `StreamJSON` is
   Claude Code's alone, and `AttnxServe` is attnx's. Read `internal/harness/{harness,chat}.go` for
   `Harness`, `Adapter`, `ChatAdapter`, `Provider`, and `Options` flags
   (`ModelEfforts`, `AutoApproveUnreviewed`, `AutoApprove`).
2. Register in `internal/harness/builtin/builtin.go` (`All`) and
   `internal/harness/builtinfacts`.
3. If hook-based, add `cli/attn/src/hooks/<name>.rs` emitting existing neutral
   evidence messages.
4. Add a fake in `internal/fakeagent/` and a conformance row per adapter in
   `internal/daemon/harness_conformance_test.go`.
5. Run `make generate-types` (updates `docs/guide/reference/harnesses.md` via
   `scripts/harnessdoc`).
6. Record probed external behavior in `docs/internal/harnesses/<name>.md`, laid
   out as `docs/internal/harnesses.md` says, and link it from there.
7. Run `make lint-harness`, `make check-types`, conformance wire tests, and the
   `verify-harness` skill.
