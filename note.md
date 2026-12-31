# Extract AgentTransport seam in `rust/attn-chats`

Introduces the harness-agnostic transport seam (`AgentTransport`, `LiveAgent`, and `LiveWatch` in `rust/attn-chats/src/chat/transport.rs`) so chat lifecycles no longer talk directly to `attn_ptyhost::harnesshost`. `HarnessHostTransport` is the sole implementation here with unchanged behavior; P5 (`s-qehrgg`, plan `s-54ex85`) will plug `AttnxServerTransport` into the same boundary.

How the chat engine now talks to agent runtimes (replacing direct `harnesshost` calls in `chat.rs`, `chat/conn.rs`, and `chat/switch.rs`):

```mermaid
flowchart LR
    Chat["Chat / Conn / Switch"] -->|start, open, stop, fence| AT["AgentTransport"]
    Chat -->|read, write, watch, flush_output, ack, exit_stderr, cleanup, pids| LA["LiveAgent + LiveWatch"]
    AT --> HH["HarnessHostTransport (this landing)"]
    AT -.->|P5 s-qehrgg| AX["AttnxServerTransport (next)"]
    HH --> PTY["attn_ptyhost::harnesshost"]
```

## Key details
- `LiveAgent::ack(seq)` runs after durable `chatlog` commits (`Conn::commit`), and `AgentTransport::fence(ctx, chat, journal)` runs before unread words return (`Conn::step`, `after_given_up`/`stay_after`, `stop_soon`, `show_not_started`). Both are no-ops on `HarnessHostTransport` that open nothing, preserving `main`'s behavior when a host record cannot be read.
- `Deps.transports` + `Harness::transport_of` route cross-harness cleanup/take-up/stop/fence calls to the owning harness's transport.
- No changes to `attn-harness`, `chatlog`, bus facts, `Cargo.toml` versions, `testdata/plays/`, or user/model-facing strings.

## Verification (on `9390e40a96`, rebased on `b4fb506d64`)
- `cargo fmt --check`: pass
- `cargo clippy --locked --tests -p attn-chats -- -D warnings`: pass
- `cargo test --locked -p attn-chats --lib`: 13/13 pass
- Added two regression tests for unreadable host records (`a_chat_whose_host_record_cannot_be_read_on_stop_fails_and_returns_words`, `a_chat_whose_host_record_cannot_be_read_on_start_after_restart_fails_and_returns_words`): verified 2/2 pass on `origin/main` (`84bde72632`), 0/2 fail on pre-fix `f22ed1c3bf`, 5/5 pass on `ff0b55f6fe`, pass on `9390e40a96`.
- Named post-rebase plays (2 host-record tests, `come_to_rest_racing_failed_go_back_starts_no_empty_agent`, `late_press_codex_shared_agent_mode_refusal_during_held_reconcile`, `stop_soon_failure_returns_words_behind_go_back`): 5/5 pass.
- `cargo test --locked -p attn-chats --test plays`: 317/317 pass, zero diffs under `rust/attn-chats/testdata/plays/`.
- `make lint-harness`: `harnesslint ok`.

## Review
- Pre-landing readers: `verify-harness` subagent, adversarial code reviewer subagent, `s-2rgk7z` tender (C25), and Orchestrator (`s-0kyshm`).
- Confirmed findings fixed: cross-harness transport lookup via `Deps.transports`/`Harness::transport_of`; moved `fence` onto `AgentTransport::fence(ctx, chat, journal)` so `stop_soon`/`show_not_started` do not open the agent; restored `main` behavior in `take_up`, `after_given_up`, and `host_gone` stderr (`LiveAgent::exit_stderr`); removed unused `Conn::gave_up`, `Conn::fenced`, and `Conn::fence_failed`.
