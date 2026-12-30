Fix `wire::module_draw::a_board_with_more_than_can_be_drawn_at_once_shows_the_rest_when_zoomed_in` failing on Linux CI (`s-1e0kyb`, run `52760608757`).

### Root causes (measured on Linux at `9245484e62`)
1. `paint_on()` in `internal/modules/builtin/draw/board.luau` slices painting at `STEP = 0.004` s. When painting finished inside `frame()` and exceeded `MOST = 40000` with `only_in_view = true`, it set `full = #order - i + 1` (`199`) and turned `attn.everyFrame(false)` off, while `frame()` returned `unread or stale` (`false`). Because `attn-tile` only rebuilds the UI tree when `frame()` returns `true`, the `"199 items are not drawn..."` warning never rendered.
2. On initial page open, `store.list` places items in 4 ms turns (`83 -> 171 -> 254 -> 339 -> 400`). `board.luau` called `fit()` once on the first batch (~85 lexicographical keys) and cleared `unplaced`, freezing zoom at ~85% instead of fitting all 400 items (38%). On slower machines placing <= 79 items in turn 1, zoom >= 88.5% left <= 200 strokes in view (`budget <= MOST`), keeping `full = 0`.

### Fix
- Track `was_full = full` around `paint_on()` in `frame()` and return `unread or stale or full ~= was_full`.
- Keep `unplaced` active across consecutive initial `store.list` batches (`fitted` / `fitting = 2`), clearing it after two quiet frames or on any user zoom/scroll/pan/nudge/commit.

### Verification
- `cd native && cargo test --locked -p attn-app --test wire wire::module_draw::a_board_with_more_than_can_be_drawn_at_once_shows_the_rest_when_zoomed_in -- --exact`: failed 2/2 before fix (`85%` shown instead of `"not drawn"`), passed 5/5 after fix.
- Named `module_draw` tests (`a_nearly_full_page_shows_all_its_strokes_again_after_another_page`, `a_page_of_long_notes_stays_drawn_when_an_agent_changes_one`, `a_board_from_before_pages_keeps_its_drawing_on_the_first_page_and_a_new_page_starts_empty`, `a_person_and_an_agent_who_change_a_board_at_once_keep_each_others_items`, `an_undo_leaves_an_item_that_an_agent_changed_or_erased_since`, `words_typed_on_one_board_stay_on_it_when_another_board_opens`, `a_stroke_whose_saving_was_cut_off_is_saved_on_its_page_after_the_person_turned_it`, `a_change_whose_saving_was_cut_off_leaves_what_an_agent_wrote_there_meanwhile`): all passed.
- `./scripts/test-go.sh --packages -run TestModulesThatAreBuiltInPassTheCheckTheirFoldersGetWhenAPersonEditsThem ./internal/daemon`: passed.
- Pre-landing review: `verify-perf` (no findings) and adversarial reader (no findings).
