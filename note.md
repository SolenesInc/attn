Landing 3b of s-ps8xkx (sessions-module-draws-attn-s-whole), behind modules_enabled.

What a module screen gains: ui.drop({key, desktop}) in the sidebar screen takes a dragged tile to that desktop (the drag's drop scope is module.sidebar while a module sidebar is drawn; a drop names only a desktop of the profile); attn.drag {from, to} for source/target marks; ui.logo({harness, state, label}) draws a harness logo in attn's state ring, with logos the app hands attn-tile whenever they load or the catalog changes.

Checks: cargo test -p attn-app --test wire 1718/1718 (module_drops: drop after an unrelated redraw and after a new module version, source takes no drop, at rest after; mutation checks: without module::desktop_at and with drops cleared per render the test fails); cargo test -p attn-tile; clippy 0; make check-native; ./internal/modules.
Reviews (Sonnet; I am Opus): verify-docs, verify-tests, verify-perf, adversarial. Taken: drops survive memoised list rows (P1), late-loading logos rebuild rows (P1), ui.logo state values documented. Perf: no idle cost (one u64 hash per feed tick).
Nothing under mobile/**; no Go change.
