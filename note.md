A new Rust crate now has to inherit its workspace's lint settings. Forgetting the table used to give a Cargo warning that still let the landing pass. An empty table silently opted out. In a daemon crate, that let a direct print to stdout through even with Clippy set to deny warnings.

The check asks Cargo which packages belong to the daemon, native app and CLI workspaces. It reads each package's TOML. The two empty `attn-features` crates keep their own Cargo setting because their job is to declare dependencies they never use in code.

Here is what happens with an empty lint table in a copy of the native UI crate. The last two lines are the fix.

```text
$ make check-workspace-lints
./scripts/blood run rustlints.main
native/crates/attn-ui/Cargo.toml does not inherit the workspace lints. Use this table in place of any local lint settings.
[lints]
workspace = true
```

The check runs at landing for changes to manifests and the checker, and in the nightly job. If the checker changes on main while a new crate is landing, the recheck applies it to the rebased result. Building attn still needs no Blood installation.
