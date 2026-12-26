# A gate builds attn's Rust crates once, not three times

`attn-foundation`, the crate that every other one builds on, read the snapshot format while it compiled. Only the build store sets that value, for the `attnd` that the Go tests start. Cargo keeps one result per crate in a folder, so each change between the two kinds of build compiled all of attn's crates again.

```mermaid
flowchart LR
  subgraph before[Before]
    a[Rust tests build<br/>21 crates] --> b[attnd for the Go tests<br/>21 crates] --> c[Rust tests start<br/>21 crates]
  end
  subgraph after[After]
    d[Rust tests build<br/>21 crates] --> e[attnd for the Go tests<br/>1 crate] --> f[Rust tests start<br/>1 crate]
  end
```

The same happened to anybody who went from `cargo test` to an app build in one worktree and back.

Now `attnd` itself reads the value and hands it to `attn-foundation` as the first thing it does:

```rust
fn main() {
    if let Some(format) = option_env!("ATTN_PTY_HOST_SNAPSHOT_FORMAT") {
        attn_foundation::buildinfo::set_snapshot_format(format);
    }
```

A daemon that believed in another format would take its running terminals for foreign ones. So a value that comes after somebody read it, or twice, stops the program.

| ai-sandbox, one worktree that had built before, load 15 to 27 | Before | After |
|---|---|---|
| `attnd` for the Go tests | 74 s, 21 crates | 83 s, 1 crate |
| `cargo test` again | 56 s, 21 crates | 29 s, 1 crate |

These are single runs. The one crate that is left in both steps is `attnd` itself, which is the largest by far.

`attnd version --json` says the same before and after, for a stamped and an unstamped build.
