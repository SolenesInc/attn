## Summary
Slice 2 of the unified markdown editor: cursor-anchored floating overlays and universal stateless `Refine` across every editable markdown document (Notebook, local repo, and outpost).

- Floating unified selection pill (`Refine` + annotate controls) anchored via Rune's `.anchored(...).anchored_in(scroll_key)` beside the selection endpoint and suppressed mid-drag until pointer release (`Phase::Up`).
- Inline floating comment popover anchored beside the selected passage, retiring the bottom-docked `agent::bar` and in-flow narrow `margin::under` cards (persistent cards float out of flow).
- Stateless `document_refine` / `document_refine_result` WebSocket RPC reusing `editorRefineTiers`, `modelCallsRunning`, and `d.refine` with disconnect cancellation, driving non-live local suggestions (carry across coalesced edits, generation-guarded retries across editor lifetimes, accept persistence, error surfacing, dismiss).
- Moved editor `on_press_outside` onto its scroll pane so overlays overlapping top/side document padding stay clickable, added `.comment` sibling handling to `margin::holds` + `Escape` dismissal on the popover card, and tracked live `comment_range` through edits.

## Verification
- `cargo test --locked -p attn-app --lib notebook` (33 passed)
- `cargo test --locked -p attn-app --test wire -- wire::notebook:: wire::markdown:: wire::markdown_annotations:: wire::vim_reading:: wire::review::a_passage_selected` (145 passed prior; re-ran `wire::notebook::mode::` 13/13 default + 13/13 `RUNE_PLATFORM=linux` after final test fix)
- `make check-native`
- `./scripts/test-go.sh --packages -race -run TestDocumentRefineAnswersWithoutAnOpenLiveDoc ./internal/daemon`
- `make lint-go`, `make check-types`, `cd cli && cargo check --locked --workspace`
- Pre-landing reviews: `S2 Adversarial Reviewer`, `S2 Perf Verifier`, `S2 Test Verifier` (all confirmed P0/P1 findings folded into fixup commit).
