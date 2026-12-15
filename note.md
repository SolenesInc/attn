OpenCode terminals (behind `opencode_terminal_enabled`, off by default) now stay inside their profile, their executable and their launch:

- Resuming or reloading a conversation the profile's live OpenCode server no longer has fails with an error that names it. Before, attn started an empty conversation under the same id.
- TUIs always run the executable their server runs. When `opencode_terminal_executable` or the installed OpenCode changes, the server moves to the new executable at the next launch or model list in which no other session of the profile uses it.
- With the setting off, nothing starts an OpenCode process, model lists included. The daemon no longer caches the catalog of a harness it does not offer, so turning a gate on takes effect without a refresh.
- Profiles share no sign-ins or prompt history. A profile's database is created by one server run on an empty data folder, so OpenCode's one-time import of `~/.local/share/opencode/auth.json` finds nothing. The server then keeps the user's own XDG folders, because OpenCode runs the agent's commands inside it. TUIs get a per-profile `XDG_STATE_HOME`. mise and aqua are pinned to their own folders, because mise's shim otherwise reinstalls OpenCode into a moved folder.
- View reports carry their launch's token, so a late report from a relaunched TUI cannot move a session.

Limits: the GitLab provider still reads the user's `auth.json` at run time. Servers share OpenCode's data folder (snapshots, logs) with the user's own OpenCode. TUIs started by an earlier build send reports attn drops until they relaunch.
