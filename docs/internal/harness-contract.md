# Harness contract

Every harness sits behind the Go contract in `internal/harness/`
and the pushed wire catalog (`harness_catalog` / `harness_logo`).

- `Harness` says who an agent is: its id, name, logo, provider, skill
  folders and owning plugin. It holds one `Adapter` per kind of session it
  runs in, `Terminal` or `Chat`.
- `Adapter` runs the harness in one kind of session and states its
  `AdapterFacts`. Its parts are `Conversation`, `ConversationStore`,
  `Events`, and the shared optional parts
  `OneShot`/`Trust`/`Transcript`/`FolderTrustReader`/`CallerResolver`/
  `Accounts`. It reaches attn through `Host`.
- `ChatAdapter` is an `Adapter` with the `ChatPart`; `Harness.Chat` holds
  only that type.

Code that holds a session resolves the adapter by the session's harness and
kind. Sessionless code names the kind it means or walks every adapter. The wire
`Harness` record carries one entry per harness with its `terminal` and
`chat` adapters, and model catalog requests name the kind.

Adapters live under `internal/harness/internal/{claude,codex,acp,plugin}`;
only `builtin`, `builtinfacts` and `conformance` may import them.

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
- **Not leaks:** `AdapterFacts` fields (every adapter states all of them), CLI hook
  adapters in `cli/attn/src/hooks/{claude,codex}.rs`, and `pty-host` title
  parsers selected via spawn `TitleKind`.

## Adding a harness

Prefer a plugin (`driver.register`, see
[Writing a harness plugin](../guide/reference/writing-harness-plugins.md))
unless the harness must ship built-in. For a built-in adapter:

1. Implement the contract under `internal/harness/internal/<name>/`: a
   `Harness` record with an embedded SVG `Logo`, and an adapter per kind
   of session.
   - Answers through one account: state it as `Harness.Provider`, under the id a
     chat harness lists it by.
   - Takes efforts that differ from model to model, such as one harness
     reaching several providers: state `Options.ModelEfforts`. Attn then adds
     no effort to a launch that names no model, and adds its default `medium`
     only for a model whose catalog lists it.
   - Has no approval reviewer but can run every tool call unprompted: state
     `Options.AutoApproveUnreviewed` without `Options.AutoApprove`. Automations
     then run on it, and the adapter approves what would ask only for a session
     whose `SessionLaunchInfo.Unprompted` is set, leaving the harness's deny
     rules in force; `auto_approve_enabled` never reaches its sessions,
     and an automation's summary carries an `approval_notice` saying it runs
     with no approval prompts. The catalog reports such a harness with
     `auto_approve` and `auto_approve_unreviewed` both true.

   Marks more than one harness draws live in
   `internal/harness/internal/marks`.

   A chat adapter implements `harness.ChatAdapter`. Its `Launch` starts the conversation in the harness host
   and returns no command, and it must state `Recovery: ByServer` and
   `ConversationIsSession`, which the conformance suite checks. A chat's
   monitor is keyed on `chat/<session>`, and its agent's process carries that
   name as its caller id in the environment a terminal's agent gets
   (`launchenv.Agent`). A chat that switches harness asks
   the adapter it leaves to `Leave`: once its running reply ends, the adapter
   parks its own session for the chat and reports `Events.Left`. The daemon
   then saves the picked harness on the session at the home and calls the
   joining adapter's `Model`, which takes the chat and resumes its own parked
   session or starts one. Each step can repeat after a crash.

   A harness whose chat speaks ACP needs no chat adapter of its own: add its
   harness definition, keyed by the harness id, to
   `internal/harness/internal/acpdef`, and the ACP adapter in
   `internal/harness/internal/acp` runs it. Its program setting is
   `<harness>_chat_executable`, and attn downloads it to
   `programs/<harness>/chat/` in attn's data folder. Each session call names attn's
   MCP server over HTTP, with a credential for that chat alone, when the agent
   states `mcpCapabilities.http`, and appends attn's launch instructions as
   `systemPrompt` when it states `sessionCapabilities.systemPrompt`, else under
   the definition's `InstructionsMeta`, else in front of the first prompt each
   of its sessions takes. They name tool calls for an agent that takes attn's
   tools and `attn` commands for one that does not.
   The adapter lists the agent's
   models and efforts from its config options of category `model` and
   `thought_level`, so an agent that offers neither has no model choice.
   `thought_level` offers the current model's efforts alone, so the
   definition's `Efforts` names how the probe learns each model's:
   `EffortsBySwitching` sets the probe's session to each model in turn
   (codex-acp 2.13.0, pi-acp 0.0.36, agy 1.5.24), `EffortsInAirMeta` reads
   the efforts claude-agent-acp 0.115.1 states to a JetBrains AIR client, and
   `NoEfforts` lists none (OpenCode 2.4.5). A model whose efforts the probe
   never learned lists none, as `effort_support` `unknown`, and only the
   model a new session starts on has a `default_effort`.
2. Register in `internal/harness/builtin/builtin.go` (`All`), its
   facts by harness and kind in `internal/harness/builtinfacts`, and add `<name>` to
   `builtinHarnessIDs` in `scripts/harnesslint/main.go`.
3. If hook-based, add `cli/attn/src/hooks/<name>.rs` emitting existing neutral
   evidence messages.
4. Add a fake in `internal/fakeagent/` and a conformance row per adapter in
   `internal/daemon/harness_conformance_wire_test.go`.
5. Run `make generate-types` (updates `docs/guide/reference/harnesses.md` via
   `scripts/harnessdoc`).
6. Record probed external behavior in `docs/internal/harnesses/<name>.md`,
   with a part per session kind it runs in, and link it from
   `docs/internal/harnesses.md`.
7. Run `make lint-harness`, `make check-types`, conformance wire tests and the
   `verify-harness` skill.
