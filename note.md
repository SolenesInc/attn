## Why

Fixes `c2418dd` (found during main review pass 245, unit G, in `60a23e87e`).

`codenav::conn::Outbox::write_to` dropped any buffered `Outgoing` message whose `written` oneshot receiver had closed. Because `Server::open` and `Server::bring_up_to_date` update `told.opened` inside `conn.notify_made`'s closure before awaiting `waiting`, canceling a `Manager::ask` while a `textDocument/didOpen`, `didChange`, or `didClose` notification was buffered in `Outbox.awaited` caused `Outbox::write_to` to discard the notification while `server.told.opened` kept the mutated hash/version. Subsequent queries for the same file then saw `known.sum == sum` and skipped `didOpen`/`didChange`, leaving the language server desynchronized.

## What changed

- Added `skippable: bool` to `codenav::conn::Outgoing` (`rust/attn-network/src/codenav/conn.rs`), set `true` only by `Conn::call` and `false` by `Conn::notify_made` / `Conn::notify`.
- Updated `Outbox::write_to` to skip a closed `written` channel only when `skippable` is `true`, and added the `codenav-outbox-writing` pausepoint for deterministic wire testing.
- Added Wire-level regression test `a_canceled_question_still_delivers_its_queued_document_notification` in `rust/attn-network/tests/codenav_cancel.rs` entering through `codenav::Manager::ask` against `testdata/language_server.sh`.

## Checks

- Confirmed `cargo test -p attn-network --test codenav_cancel` fails without the `skippable` guard (0 `textDocument/didOpen` logged for `repo/b.go` before `textDocument/hover`).
- Passed `cargo fmt --check`, `cargo test -p attn-network --test codenav_cancel` (0.41s), `cargo test -p attn-network` (all 26 existing tests), and `cargo clippy -p attn-network --all-targets -- -D warnings`.

## Review

- Adversarial reader: no findings.
- `verify-tests`: flagged initial internal unit test in `conn.rs` (testing private `Conn`/`Outbox` and non-promise `Conn::call` skip detail); replaced with Wire-level `Manager::ask` test in `rust/attn-network/tests/codenav_cancel.rs` per its recommendation.
