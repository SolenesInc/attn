## Summary
Slice 3 of the unified markdown editor: inline WYSIWYG grid table editor at the full table width, replacing raw-pipe editing for standard GFM tables while keeping an explicit wide raw-markdown toggle (`</> md` / `Grid`).

- Extended `native/crates/attn-app/src/notebook/editor/table.rs` with `Align`, `TableModel` (parse rejecting indented or wider ragged rows to prevent silent loss, streaming aligned GFM serializer escaping `|` and flattening line breaks, row/column/alignment mutations), `TableEdit` (with per-row revision tracking and model matching across unrelated remote edits), and `cell_selection_in_line` mapping unescaped offsets back through escaped `\|` and UTF-8 bytes.
- Added virtualized, inactive-row-memoized grid row builders in `table_view.rs` (`header_row`, `body_row`, bottom ghost `+ Row`, toolbar alignment cycling / `+ Row` / `+ Col` / `− Row` / `− Col` / `</> md`), plus padded `attn-ui` door helpers matching `document_style`'s rendered table rules at `wide_block_width`.
- Keyboard navigation inside focused cells: `Tab` / `Shift+Tab` (appending a row from the final cell), `Enter` (advancing/appending in column), `Up` / `Down` exiting cleanly to adjacent lines, `Escape` closing back to the selected rendered table, `Cmd/Ctrl+Z` / redo preserving `block_id` and grouping edits per cell via `Doc::replace_minimal` (reusing `minimal_edit`), `Cmd/Ctrl+F` opening Find, and pure cell moves avoiding unnecessary `edited_editor` full-doc scans.
- Typing writes single-cell inline splices and defers aligned column padding to structural edits, raw toggle, or grid exit when `dirty`.
- In-cell text selections trigger the floating selection pill (anchored directly to the active cell key via `.on_input_selection`), clear cleanly and restore cell focus via `back_to_the_note`, and keep non-live `Refine` accepts safe inside table cells. External/remote rereads and live-doc splices restore focus via `restore_table_focus`.

## Verification
- `cargo test --locked -p attn-app --lib notebook` (37 passed)
- `cargo test --locked -p attn-app --test wire -- wire::notebook:: wire::markdown:: wire::markdown_annotations::` (131 passed prior; re-ran `wire::notebook::mode::` 14/14 default + 14/14 `RUNE_PLATFORM=linux` after test field fix)
- `make check-native`
- Pre-landing reviews: `S3 Adversarial Reviewer`, `S3 Perf Verifier`, `S3 Test Verifier` (all confirmed P0/P1 findings folded into fixup commit).
