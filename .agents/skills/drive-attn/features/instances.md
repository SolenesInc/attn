# Instances

An instance is an install of attn under its own name. Each instance keeps its daemon, app, data folder, ports, and links separate from every other instance, so you can develop and test attn without touching the attn you work in. The install without a name is production, and `dev` is the instance for everyday development. [instances.md](../../../../docs/internal/instances.md) in the internal docs is the developer reference, and [SKILL.md](../SKILL.md) explains how to start an instance for a run and how to clean it.

- **People:**
  - In a checkout, `make build` builds the commands. With `INSTANCE=<name>`, `make install` installs the instance's app, `make run` installs and opens the app, and `make install-daemon` replaces the daemon, `attn`, and the PTY host in the installed app, and restarts the daemon. `make dev` does the same as `make run` for `dev`.
  - In a shell, `attn instance-env` selects an instance. `attn instance`, `attn daemon ensure`, `attn daemon stop`, and `attn version` then act on that instance.
  - The title bar of a named instance's app shows the instance's name. Production shows no instance name.
- **Agents:** agents run the same commands. An agent that works on attn selects an instance in its shell first, because its `attn` commands act on the attn instance that runs the agent. An agent that an instance runs already acts on that instance.
- **Triggers:** an instance's app starts its daemon when the app opens, and starts the daemon again whenever the daemon is not running.

## Differs

- **What stays separate:** each instance has its own profiles, sessions, garden, settings, and Notebook folder. A harness's own home folder, such as `~/.claude`, belongs to the user rather than to an instance, so an instance uses the real harness homes unless its environment names others, as the instance shell does.
- **Production:** `attn instance clean` and `attn instance stop-app` refuse to act on production unless you pass `--force`. Never pass `--force`.
- **`dev`:** the `dev` instance always uses port 29849. Like production, and unlike other named instances, `dev` writes attn's skills into the user's harness homes: the skills of plugins, a pointer that replaces the retired attn skill, and attn-workflow when it is turned on.
- **Ports:** an instance's name decides its port. If another instance already holds that port, `attn instance claim-port` takes the next free port. Every install claims the instance's port first.
- **GitHub:** a named instance does not ask the real GitHub about pull requests unless `ATTN_GITHUB_POLLING=on` is set.
- **Releases:** an app built from a checkout never checks for a newer release, so no notice of a newer release can appear in that app.
- **Notebook:** `attn instance clean` removes the instance's default Notebook folder, but keeps any folder named by a profile's `notebook.root` setting.
- **Daemon restarts:** `attn daemon stop` leaves the terminals running, and the next daemon has them again. `attn daemon stop --terminals` ends those terminals too.
- **Linux:** on Linux, the installed app is a folder instead of a bundle, and an install registers the instance's links with the Linux desktop. macOS registers links on its own, so `attn instance register-scheme` refuses to run on macOS.

## Traps

- A shell without a selected instance acts on production, and so do `make install`, `make run`, and `make install-daemon` when run without `INSTANCE=<name>`. While an instance is selected, `attn session list` and most other commands print `[attn instance=<name> …]` on stderr. If a command that normally prints it, such as `attn session list`, does not, the command acted on production.
- `make build` replaces `./attn` and `./attnd` for everyone who uses the same checkout. Build in your own checkout while others work in this checkout.
- `./attn` and the installed app can come from different builds. Because `attn daemon ensure` replaces a running daemon from a different build, running `./attn daemon ensure` can replace the app's own daemon. To avoid replacing the app's daemon, run `daemon ensure` with the binary that `attn instance resolve --field appCli` prints.
- `(daemon socket present)` in `attn instance` means only that the socket file exists. That file stays behind after the daemon stops. Compare the process ID in `attn.pid` inside the instance's data folder to tell whether a daemon is running or was replaced.
- The title bar cuts off an instance name longer than about 13 characters. The accessibility tree holds the full name.
- `attn instance list` shows the instances of everyone who works on this machine. Never stop, clean, or drive an instance that you did not start.
- Never delete an instance's data folder by hand, because `attn instance clean` reads that folder to find which processes to stop. `attn instance clean` refuses to run if it cannot stop the app, or if the data folder is a copy of another folder whose processes still run.

## By hand

- **Full install:** this check needs an instance of your own and time for a build. Change a string that the daemon prints, then run `make install INSTANCE=<name>`. Running `attn version --json` from the installed app then shows the same `sourceFingerprint` that `bash scripts/source-fingerprint.sh` prints for the checkout, and `attn instance list` names that checkout.
- **Daemon-only install:** this check needs the same instance with its app open. Change the daemon's code, then run `make install-daemon INSTANCE=<name>`. The daemon gets a new process ID and the new fingerprint, the app reconnects to the daemon, and the terminals keep running. If you run the command again without another change, the daemon keeps its process ID.
- **`make run` on macOS:** this check needs the macOS VM ([macos-vm.md](../../../../docs/internal/macos-vm.md)), because `make run` brings an app window to the screen. The app opens through Launch Services, which does not pass on the shell's environment. As a result, the daemon that the app starts has none of the stand-ins from the instance shell. The app's title bar names the instance, and `ps eww` on its daemon shows no `ATTN_MOCK_GH_URL`.
- **Links on macOS:** this check needs the same macOS VM with two instances installed. Open an `attn-<name>://` link for each instance. Each link opens in its own instance's app.
