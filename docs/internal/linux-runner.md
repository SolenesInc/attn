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

- **Keep diagnostic runs off the landing runner:** send repeat runs, soaks, and
  reproductions to `attn-linux` (`--provider ssh --target attn-linux`), never to
  the primary landing runner, which landings queue for. The one exception is
  `scripts/rust-train.mjs`, whose jobs go on beside a landing and are then held
  to half of the machine's threads.
- **Edit on the host:** `sync` overwrites guest edits in
  `~/.local/share/attn-linux-runner/<checkout>/source`.
- **Apple Silicon Lima/OrbStack VMs run ARM64 Linux:** leave x86_64
  verification to CI.
- **Reprovision after toolchain changes:** rerun `provision` after edits to
  `.github/actions/setup-linux-app-deps/packages.txt`, `go.mod`,
  `.tool-versions`, or `rust-toolchain.toml`.
- **Shell operators in `run`:** pass an explicit shell, e.g.
  `run -- bash -c 'cmd1 && cmd2'`.

## Landing runner

`scripts/land-linux.sh` runs a landing's selected scenarios on a warm SSH
machine that `attn.landRunner` names, instead of GitHub's Acceptance soak
workflow.

```sh
git config attn.landRunner ssh:<target>          # first choice (applies to all worktrees of the clone)
git config --add attn.landRunner ssh:<target2>   # fallback machine (put shared/busy hosts last)
git config --unset-all attn.landRunner           # scenarios return to GitHub Actions
```
