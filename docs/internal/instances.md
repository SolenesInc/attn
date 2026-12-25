# Instances

Each named instance has its own data dir, socket, ports, app, and bundle id.

```sh
eval "$(attn instance-env <name>)"   # fish: attn instance-env --fish <name> | source
attn instance                        # show active selection
attn instance resolve --field <f>    # read paths (never derive them by hand)
attn instance clean <name>           # stop processes and remove data/notebook (--keep-app keeps app)
eval "$(attn instance-env --unset)"
```

- `attn` (Rust CLI) and `attnd` (the daemon) install side by side; never copy one
  without the other (`make build` writes both, with the Go `attnd`).
- Run full macOS `make install INSTANCE=<name>` outside the sandbox so signing
  uses `security find-identity` instead of ad-hoc signing (preserving macOS
  privacy grants). For staged update installs (`WITHOUT=<outpost>`), see
  `attn update start --help` and
  [Using outposts](../guide/reference/using-outposts.md).
- `make rust-app && make install-staged INSTANCE=rust` installs or renews the
  `rust` instance's app with the Rust daemon. That app takes no update. What its
  `attnd` refuses is in
  [LEFT_OUT.md](../../rust/attnd/LEFT_OUT.md#until-the-rust-attnd-is-released).
- Named instances disable real GitHub polling by default (`ATTN_GITHUB_POLLING=on`
  enables it) and enable UI automation automatically (`ATTN_AUTOMATION=1` enables
  it on production).
- **Daemon environment (`daemonctl.BirthEnv`):** a started daemon inherits only
  login basics (excluding login-session IDs like `XDG_SESSION_ID`), `DEBUG`, and
  non-session `ATTN_*` variables (plus systemd user-manager env when launched by
  systemd). `ATTN_DATA_DIR` moves only paths without explicit overrides;
  inherited `ATTN_SOCKET_PATH` and `ATTN_DB_PATH` take precedence, so select a
  named instance inside a session.
- **Starting a daemon from inside a session:** `ATTN_SESSION_HOME` and
  `ATTN_SESSION_BINARY` prevent another build from replacing or migrating
  production. Never bypass them with `env -i` and no named instance: clearing
  `ATTN_SESSION_HOME` lets a test build hit production.
- **Cleanup:** always run `attn instance clean <name>` when done. Never delete
  an instance data directory by hand—`clean` needs the worker and PTY host
  registries inside it to stop running processes. If `clean` reports a process
  it could not confirm or stop, leave it alone and hand the output to the user.

## Other platforms

- macOS UI/recordings: [macOS VM](macos-vm.md) (`scripts/vm`)
- Linux packaged-app runner: [Local Linux runner](linux-runner.md)
- Windows (WSL2) VM: `scripts/windows-vm --help`
