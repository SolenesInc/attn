Port `TestAnAgentOnAnOutpostWaitsForAnEventOfAHomeTileUntilItsLimitOrTheLinkDrops` from Go (`cmd/attnd/tile_wait_outpost_stack_test.go`, which still invoked removed `module push`) to Rust `attn-testworld` (`rust/attn-testworld/tests/wire/tile_wait_outpost.rs`) using `module install`, sharing MCP helpers in `tests/wire/mcp.rs` and adding `Clock::await_disarmed` / `PairedOutpost::drop_link`.

- Seed: `s-wndsg3`
- Proof: paired planted-bug proof (`std::mem::forget(timer)` on `ctx.done()` in `hear_tile`) failed both the Rust port and the Go test (with `module install`); clean pass after revert on `cargo fmt`, `cargo clippy --locked -p attn-testworld --all-targets`, `make lint-go`, and the 3 affected `attn-testworld` wire tests.
