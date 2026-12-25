Switching between builds of attn's Rust code no longer compiles the same crates again. After building the app, building its tests used to compile 54 crate targets a second time, the whole UI library included. Now it compiles none of them again. In the daemon's workspace, testing one crate after a full build compiles nothing.

Cargo keeps a separate copy of a crate for each set of optional features that a build asks for. The app alone asked for fewer features than the app with its tests, so each got its own copies. The daemon has 24 crates, and testing almost any one of them asked for yet another set.

Each of the two workspaces now has a small crate without code, `attn-features`. Its manifest names the features that only some crates ask for. Every other crate reaches it, so every build asks for the same set:

```mermaid
flowchart LR
  subgraph before
    A1[build the app] --> R1[UI library, set A]
    T1[build its tests] --> R2[UI library, set B]
  end
  subgraph after
    A2[build the app] --> F[attn-features]
    T2[build its tests] --> F
    F --> R3[UI library, one set]
  end
```

Measured on Linux as crate targets compiled and folder size, each column in a fresh folder:

| Step | Before | After |
|---|---|---|
| App, then its workspace's tests | 247 + 117 compiled, 14.8 GB | 256 + 57 compiled, 11.4 GB |
| Daemon workspace's tests | 499 compiled, 20.2 GB | 502 compiled, 20.7 GB |
| Then the tests of 4 crates and a build of the daemon | 239 more compiled, 32.9 GB | 0 more compiled, 20.7 GB |

A new check keeps it that way. It runs with `make check-native`, `make check-rust` and CI, for Linux and macOS, and says what is missing:

```
cargo-feature-drift: these builds in native/ compile crates again that the whole workspace has with more features:
  mlua v0.12.2 on aarch64-apple-darwin lacks serde in `cargo build -p attn-app`, ...
Name the missing features in the Cargo.toml of native/'s attn-features, ...
```

Three trade-offs:

- The Rust daemon now carries tokio's pausable test clock. Nothing pauses it outside tests, and it cannot be paused in the daemon's main runtime, which has several threads.
- The app compiles five more small libraries: four for reading script values with serde, and one that speeds up checksums.
- `attn-livedoc` and `attn-markdown` stay outside, because the app compiles them too and must not pull in the daemon's libraries. Testing one of those two alone can still compile a few crates again.
