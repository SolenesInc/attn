# The gate's clone always uses the same cargo

Since 7b7b83d237 all gates of a machine check Rust in one clone. mbx sets `HOST_CC` for its builds. When a gate with mbx in its PATH followed one without it, or the other way round, Cargo built the C libraries and nearly all of attn's crates again. One gate held the clone for 330 seconds this morning, most likely for this reason, and the next one waited for it.

The clone now always uses plain Cargo, whatever the PATH of the landing agent has.

| Two checks in a row in the clone | Seconds | Compiled |
|---|---|---|
| PATH without mbx, two landings on | 74 | 25 crates |
| Then PATH with mbx, another landing in between | 19 | 8 changed crates, no C library |
