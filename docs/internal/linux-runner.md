# Local Linux runner

`pnpm --dir app real-app:linux <cmd>` runs the Linux packaged app and scenarios
on a Lima VM, OrbStack VM, or SSH Ubuntu 24.04 host (passwordless sudo
required). Run `pnpm --dir app real-app:linux --help` for subcommands, sync
behavior, and provider flags (`ATTN_LINUX_PROVIDER`, `ATTN_LINUX_VM`,
`ATTN_LINUX_SSH_TARGET`, `ATTN_LINUX_SSH_CONFIG`).

```sh
pnpm --dir app real-app:linux provision --provider ssh --target attn-linux
pnpm --dir app real-app:linux test --provider ssh --target attn-linux -- --scenario native-sidebar-session
pnpm --dir app real-app:linux soak --provider ssh --target attn-linux --scenario native-sidebar-session
```

## Traps

- **Edit on the host:** `sync` overwrites guest edits in
  `~/.local/share/attn-linux-runner/<checkout>/source`.
- **Apple Silicon Lima/OrbStack VMs run ARM64 Linux:** leave x86_64
  verification to CI.
- **Reprovision after toolchain changes:** rerun `provision` after edits to
  `.github/actions/setup-linux-app-deps/packages.txt`, `go.mod`,
  `.tool-versions`, `rust-toolchain.toml`, or the mbx version in
  `app/scripts/real-app-harness/vm/provision.sh`.
- **`build`, `test` and `soak` use the debug `attnd`:** set
  `ATTN_RUST_ATTND_PROFILE=release` to measure speed, on a machine with more
  than 16 GB of memory.
- **`cargo` runs through mbx on x86_64:** `provision` installs the version and
  the settings, and the guest's `PATH` puts mbx's `cargo` first. Set
  `MBX_DISABLE=1` for a build with plain Cargo.
- **Shell operators in `run`:** pass an explicit shell, e.g.
  `run -- bash -c 'cmd1 && cmd2'`.
