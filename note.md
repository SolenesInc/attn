**YOLO in a Claude chat is now Claude Code's own bypass mode.**

Before, YOLO ran Claude in `acceptEdits` and attn answered yes to each call. Claude Code runs your `PermissionRequest` hooks before it asks, so a hook that calls a model ran for every command: one chat's 46 Bash calls cost 39 model calls.

| Chat mode | Claude's mode | Your `PermissionRequest` hooks |
|---|---|---|
| Accept edits | `acceptEdits` | run when a call needs permission |
| Auto | `auto` | unchanged |
| YOLO | `bypassPermissions` (was `acceptEdits`) | no longer run |

Trade-offs:

- Every Claude chat now starts with `--allow-dangerously-skip-permissions`, because Claude refuses a later switch to YOLO without it. The flag alone bypasses nothing.
- Claude Code refuses that flag as root, so Claude chats no longer start where attn runs as root.
- A Claude process that an older attn started refuses the switch to YOLO until it restarts. attn still answers yes to its calls.
