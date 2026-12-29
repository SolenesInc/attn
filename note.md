The nightly check of the Claude SDK port now starts from what it compiled the night before. That should bring it from 21 minutes to about 17, under Victor's limit of 20 for any full list.

This check compares attn's own port of the Claude SDK with the original, on four versions of Claude Code. On 29 December it spent 4.6 of its 21 minutes compiling 211 Rust crates, and only 7 of them are attn's own. The others change rarely, so they now stay attached to the nightly run as a file, and the next night takes them. The Mac jobs have worked this way since 28 December: attn's native tests went from 36 to 18 minutes.

The night of 30 December keeps the first build and is as slow as before. The night of 31 December is the first that starts from it. When no kept build is found, the job says so and compiles everything, as today.
