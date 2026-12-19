Landing 2 of sessions-module-sidebar-place-mac (s-dw3nwh), behind modules_enabled (off by default).

What: module screens draw in the Mac app's sidebar (per-profile setting sidebar.screen) and in module tiles, fed attn's data as keyed changes; attn.run open/settle/snooze/unsnooze with outcomes; next/previous agent follow the sidebar screen's order while the attention queue flow is on; the built-in Sessions screen.

Checks: cargo test -p attn-app --test wire (1667 pass, 5 new in wire/modules.rs, each new regression test shown failing without its fix), cargo test -p attn-tile, clippy clean, make check-types, make lint-go, daemon module tests incl. TestModulesCheckEveryScript and the new TestAModuleScreenOpensInATileAndTheSidebarOnlyWhileModulesAreOn. Live in the macOS VM on a copy of real data: screenshots of both sidebars, 60 s idle frames 167 (attn's own) vs 168 (module).

Review: four adversarial readers (correctness, surfaces, machinery, perf); fixed: steps ignored the attention queue flow, the sidebar screen counted as shown while the window was hidden, module work while modules are off, UTC snooze times, unscrollable owed list, duplicated show-tile and profile filters, retired names, comments. Found live and fixed: module screens drew with the light palette (draw_screen ignored the app's appearance) and the Sessions screen named colors attn's palette lacks.
