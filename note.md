# `attn instance stop-app` leaves production alone unless forced

An agent's script ran a bare `attn instance stop-app` in a shell that selected no instance, and it quit the production app four times. The command now refuses production unless it gets `--force`, as `attn instance clean` already does:

| Selected instance | Before | Now |
|---|---|---|
| none, `ATTN_INSTANCE=default`, `--instance default` or `--instance ""` | quits production | exits 1, names the app, and says to pass `--instance <name>` or `--force` |
| any other instance | quits that app | the same |

`make install` and the app's own update quit production on purpose, so `scripts/install-app-tree.sh` passes `--force` when it installs production. The script runs the `attn` built in its own checkout, so updates between builds from before and after this change work in both directions. If a checkout moved without a rebuild, the install of production stops before it touches the installed app. Build again to continue.
