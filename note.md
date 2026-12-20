# Module lists share one scroll, fold and order sections, and sit in a well

Landing 1 of 4 of seed s-ps8xkx (the Sessions module draws attn's whole sidebar), behind `modules_enabled` (module screens exist only with it on).

- `ui.list` gains `scrollY = false` (scrolls with the part around it, among other parts and other lists of the same kept list), `sections` drawn in the order named, and `folded` (a section's head without its items). One cursor walks every `ui.list` drawn from one kept list, in drawn order; Return uses the `onOpen` of the list that draws the row.
- `ui.well` draws the tonal well attn's sidebar holds owed turns in.
- The measure cases at 1,000 sessions now draw each section's head (first commit, so the cases ran before and after the list change).

Used by landings 2 to 4, which rebuild attn's own sidebar (`queue_view.rs`) as the built-in Sessions screen.

Checks: `cargo test -p attn-tile` (new screens test for shared scroll, section order, folding and the cursor across lists); measure `list` on Linux before and after (worst sliced turn 4.90 ms before, 4.86 ms after; slice is 8 ms). No shipped screen changes, so nothing draws differently yet.
