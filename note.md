The `attn` command line can no longer gain a production `.unwrap()`, `todo!` or `unimplemented!`. Clippy, Rust's linter, now rejects all three in `cli/`, so `make check-cli` and the landing gate fail on them.

Nothing runs differently: `cli/` had none of these outside its tests. Test code may still unwrap and expect.

The setting is in two places. `cli/Cargo.toml` lists the three lints for both packages in `cli/`, and the new `cli/clippy.toml` exempts tests. The two broad lint groups already denied there, `all` and `pedantic`, now have a lower priority so that single lints can be listed beside them.

This covers `cli/` only. The daemon in `rust/` and the app in `native/` are separate changes.
