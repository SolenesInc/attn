A tile script that catches errors in a loop (`while true do pcall(spin) end`) can no longer freeze attn. The watchdog now stops it like any other endless loop, and the tile's neighbors keep drawing.

To fix this, `rune-luau`, the crate that runs tile scripts, moved from the Rune fork to `native/crates/rune-luau`. attn is its only user, and upstream Rune deleted it. The Rune pin and the patched `luau0-src` are unchanged. The web, native-code and file-watch parts that attn never builds are gone.

One overrunning task no longer takes others down with it: timers and `attn.run` answers that come due in the same frame wait for the next one.
