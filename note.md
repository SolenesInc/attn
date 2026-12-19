## What changed

Horizontally centers the `attn doc` page column across every surface where it renders (Notebook `.attndoc`, Launcher notes, Seed tiles, Garden drawer, and Asks side panel):

- `native/crates/attn-ui/src/system/door/attndoc.rs`: added `.self_center()` to `page()`, matching `blocks::reader`, `blocks::block`, and `notebook::editor` so Normal (`640pt`) and Wide (`1080pt` on wider panes) sit centered in the available space instead of flush-left.
- `native/crates/attn-app/src/garden/sheet.rs`: matched `seed_annotations` to the active `attn doc` measure (`WRITTEN_MEASURE` / `ATTNDOC_WIDE_MEASURE`) with `.self_center()` so the `Annotate` strip aligns under the centered Seed plan.
- Added wire tests `attndoc_page_is_horizontally_centered_in_normal_and_wide_modes` and `seed_tile_a1_plan_and_annotations_are_horizontally_centered_in_normal_mode` asserting pixel-centered layout bounds and `runtime_is_at_rest()`.

## Verification

- `cd native && cargo test -p attn-app --test wire -- notebook::attndoc notebook::new_note garden::attndoc` — 38/38 passed
- `make check-native` — passed (0 warnings)
