# Simplify and clean up after durable chat (`s-zd3cvp`)

Cleaned up the durable chat implementation across `attn-harness`, `attn-chats`, wire protocol, and `attn-app` (net `-136` product lines across 24 non-test files, `+224/-360`), while fixing late go-back word return, scoping working-timer wakes to visible panes, and tightening test coverage.

## What changed

1. **Wire & stored-request simplification (`attn-harness`, protocol, `attn-chats`)**
   - Removed unused `ChatState.requests` from the wire schema (`internal/protocol/schema/main.tsp`) and regenerated Go, Rust, and mobile bindings (`api 58`). Stored request deduplication stays intact in `chatlog`.
   - Retired `RequestDoc` immediately on settle so only pending `Stop` and go-back `Send` requests hold a `RequestDoc`; settled requests replay permanently from kernel `submissions`. Removed `SETTLED_REQUEST_WINDOW`, `prune_settled_requests`, `next_request_seq`, `StoredRequest.seq`, `RequestStatus::is_settled`, and `retire_requests`. Legacy `v0.20.0` docs reopen and replay cleanly.
   - Settled accepted cross-harness switch requests as `Done` (dropped the pending `Model` path and `unswitch_failure`), so retrying a switch id matches the initial accepted reply while `pick_failure` remains the single error surface.

The simplified request storage flow:

```mermaid
flowchart LR
  Cmd["Client request (request_id)"] --> Admit{"Pending Stop or go-back Send?"}
  Admit -- yes --> Doc["Write RequestDoc + kernel submission"]
  Doc --> Settle["Run/go-back settles"]
  Settle --> Retire["Retire RequestDoc, update kernel submission"]
  Admit -- no --> Sub["Write kernel submission only (Done / Refused / Failed)"]
  Retry["Retry same request_id"] --> Lookup["chat.request(id): live RequestDoc else kernel submission"]
```

2. **Go-back word return and idle-agent guards (`attn-chats`, `attn-harness`)**
   - When a go-back fails late (`stays`, `stay_after`), queued person messages behind it move to `unsent` and their words return to the composer.
   - `serve_stored` (`need_stored = true`) and `go_back` (`ran`) prevent spawning an empty idle agent when a racing follow-up or `head.undoes` recovery leaves `stored()` empty.
   - Removed the dead `return_words()` call on `Ok(())` in `goback.rs::run_go_back`, factored `Applied::carried_permission_mode` and `Kept::fail_pick`, and inlined `Step::apply_permission_mode`.

3. **Visible-pane working timer & local reveal sync (`attn-app`)**
   - Scoped `working_next_change` to panes the person can actually see (`SurfaceVisibility::layout(state).seen_by_the_person().visible_panes(&state.facts)`), eliminating idle wakeups for folded or off-screen working chats.
   - Added `PaneVisibilityKey` (`window_visible`, `tiles_obscured`, `desktop_id`, `body_leaves`) and `sync_pane_tick` in `poll` and `poll_tile_window` so revealing a working chat locally (Focus Mode exit, widening from shelf, unfolding, switching desktops, closing an overlay) immediately updates wall time and arms the next tick.

4. **Tests**
   - Tightened `late_press` plays to catch all four mode/model pick guards (`P1_1`, `G16`, `G10`, `G15`), added mutation-verified plays guarding `stay_after`, `need_stored`, and `ran`, tightened `switch` tests (removed duplicate test, paused at `chat-switch-left`), updated the 41 `testdata/plays` golden `"gives"` snapshots via `ATTN_PLAY_RECORD=1` to drop the removed `"requests"` field, and added `attn-app` wire tests for folded rest and local reveal ticking.
   - Included a standalone test-only commit updating two `module_draw_launcher` wire assertions (`board_in_the_launcher_makes_a_board_under_an_id_of_its_own_and_opens_it`, `the_picker_makes_a_board_of_a_name_that_no_board_has_from_an_empty_desktops_launcher`) for unique board ids from `45946dc058`.

## Review & verification

- Verified with `verify-harness`, `verify-tests`, and `verify-perf` (recorded on `s-zd3cvp`), plus Reviewer re-review (`durable-chat-cleanup-rereview.md` on `s-m33cx1`) approving `083d569f0f` with 0 P0/P1 findings remaining.
- Targeted suites passed on the exact rebased diff (`fmt`, `clippy`, `make lint-harness`, `make check-types`, `chatlog` 3/3, `plays` 10/10, `attn-app --test wire` 3/3, `testworld` `chat_requests::` 26/26, `paused_chat::` 8/8, `switch` 2/2).
