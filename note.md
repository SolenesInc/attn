Move attn's Rune pin to the fork main that can fence tile scripts (seeds s-zyj8gb and s-08fb3r, plot s-77kjcb). Nothing in attn uses it yet. The tile host (s-phzj3n) is the first thing that will.

- rune-luau gains three limits:
  - `ScriptOptions::start_limit` budgets a script's start apart from its entries.
  - `Script::set_time_limit` sets the budget of later entries.
  - `ScriptOptions::node_limit` with `Script::begin_frame` caps the nodes a script builds in one frame.
- The fork carries Luau (`vendor/luau0-src`) with interrupts inside its long built-in loops. The watchdog now cuts `table.sort` of a million numbers, `string.upper` of 32 MB, and the like, instead of holding the thread until the call ends. The fork's `fork_hostile_tests` checks 18 built-ins and an endless loop on every pin bump. `native/Cargo.toml` repeats the fork's new `luau0-src` patch line, which cargo calls unused until rune-luau joins `native/`.
- The same main brings tile-motion's three fork commits (s-08fb3r): live values redraw a canvas without a commit, `ui.live` binds with no render, and a syntax error names its file and line.
- `scripts/rune-bump` releases the machine's Rune lock when it exits. The sccache server its build started used to inherit the lock's fd and hold it for 10 idle minutes, so the next `rune-bump` waited that long.
