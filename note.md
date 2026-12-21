Fixes four findings from review-main pass 178 unit Z (`s-evasht`), one commit per bug:

- **38a82b4** (`internal/daemon/module_source.go`, `internal/daemon/desktop_tiles.go`): Preserve and canonicalize `subject` (capped at 4 KiB) in `moduleTileParams` and accept canonical matches in `effectiveTileParams` while refusing subject changes on an existing module tile.
- **3ffcddb** (`native/crates/attn-tile/src/nodes.rs`): Prefix `ui.button` icon keys through `doors.borrow().part(key)` so `attn.focus` and `ui.popover` anchors reach icon buttons in their own drawing without colliding across duplicate tiles.
- **e08c27a** (`native/crates/attn-tile/src/{fields,doors,nodes,host}.rs`): Track whether each `ui.field` handles Escape (including `onKey` presence and `whenEmpty`) and check live emptiness in `Scripts::escape` so Escape is routed past fields that will not handle it. (Registered against `c1a7be882`; culprit is `e11c22875`.)
- **0f67e7c** (`internal/daemon/module_on_call_wire_test.go`): Synchronize process 2 and 3 exits via `ModuleProgramEnded`, capture `ctl/linger` before emitting `inbox/ending`, and ignore prior-process `inbox/ending` events to eliminate the `ctl/linger` / FIFO race (`4×20` concurrent `-race`: 80/80 pass).

Verification: `make lint-go`, `make check-types`, `make check-native`, `cargo test -p attn-app --test wire -- module_escape module_subjects`, `cargo test -p attn-tile --test screens`, targeted daemon `-race` tests, mutation check on `0f67e7c`, and fresh pre-landing review (`verify-tests` + adversarial reader).
