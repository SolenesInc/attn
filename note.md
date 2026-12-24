The unshipped Rust daemon's code now has attn's modules, command catalog, surfaces, plugin installation and built-in guide. Nothing you run changes: no app or package carries the Rust daemon, and the Go daemon calls none of it.

Both languages read the same shared files (the command catalog YAML, the built-in modules, the guides). What a Rust piece answers is checked against answers that the Go code printed.

```mermaid
flowchart LR
  shared[Catalog YAML, built-in modules, guides] --> go[Go daemon, shipped]
  shared --> rust[Rust crate attn-modules, unshipped]
  go -- prints expected answers --> goldens[Test case files]
  goldens -- must match --> rust
  rust --> script[Rust script engine: name suggestions]
```

Before the Go daemon may call any of this, one difference matters most: a module settings file that defines the same table twice in a way TOML forbids is refused by the Rust reader, where Go reads it. The other known differences are listed in `rust/attn-modules/LEFT_OUT.md`.

The Go guide package gained a way to read the guide from any folder, so tests can fix its pages. The guide it prints is the same.
