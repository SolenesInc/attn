# Module programs and data

A module program is a home-machine process declared under `[program.<name>]` that writes module data and handles `[command.<name>]` calls.

## Lifecycle and files

- Programs start only when the user starts them from outside an agent session (agents cannot start them). Check status and stderr log paths with `attn module programs`.
- Each program runs in a fresh copy of the applied version's files. Store durable state (caches, sessions, pictures for `ui.image`) in the folder named by `ATTN_MODULE_FILES`; a user-run setup script can locate that folder with `attn module files <module>`.
- Applying a version that changes only screens, data, or commands leaves running programs running. Changing `[program.<name>]` or any non-screen file stops the program in state `changed` until the user starts it again.
- `start`: `"always"` restarts on crash (stopping in `parked` in `attn module programs`, shown as `crashed` in `attn.programs`, if it crashes repeatedly). `start`: `"on-call"` spawns only while a command call is open and closes stdin when idle (never running two instances at once). `every`: `"1m"` runs periodically and cannot handle `[command]` entries.
- On stop, attn closes stdin and terminates the process 3 seconds later; stdout lines written before exit still apply.
- On the desktop, screens read program states in `attn.programs` (keyed `<module>/<program>`): `stopped`, `changed`, `crashed`, or `started`.
- For `ui.image` pictures, write to a temp file in `ATTN_MODULE_FILES`, rename atomically, and only then reference the name in module data. Use a new filename when replacing an image, because attn caches a loaded picture while the screen stays shown.

## Stdout / stdin JSON protocol

Write one JSON object per line to stdout (a line over 16 MiB terminates the program):

- `{"put": ["inbox", "chats", "111"], "value": {...}}` — sets a path under a declared `[data.<name>]`. After an initial map put, put changed items individually so screens redraw only changed rows.
- `{"remove": ["inbox", "chats", "111"]}` — removes the value at that path.
- `{"changes": [{"put": [...], "value": ...}, {"remove": [...]}]}` — applies a batch atomically as one save and one screen update (on error, none applies and stderr logs why).
- `{"get": ["inbox", "chats"]}` — reads a path (including `keep = true` data across restarts). attn replies on stdin in order, seeing earlier lines: `{"got": [...], "value": ...}`, `{"got": [...]}` when absent, or `{"got": [...], "reason": "..."}` on refusal.
- `{"done": "<call>", "outcome": "ok" | "refused" | "unknown", "reason"?: "..."}` — answers a command call (`reason` on `refused` or `unknown`).

For each command call, attn writes `{"call": "<run id>", "command": "<name>", "args": {...}}` to stdin. Answer each call once (in any order); unanswered calls end `unknown` if the program exits. attn never hands the same `run id` twice, so you can pass it as an idempotency key to external services.

Agents and users can also read and write `[data.<name>]` directly with `attn module data get`, `attn module data put`, and `attn module data remove` (where `by` allows the caller) and run commands with `attn module run`.
