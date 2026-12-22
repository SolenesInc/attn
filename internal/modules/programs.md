# Module programs and data

A module program is a home-machine process declared under `[program.<name>]` that writes module data and handles `[command.<name>]` calls.

## Lifecycle and files

- Programs start only when the user starts them from outside an agent session (agents cannot start them). Check status and stderr log paths with `attn module programs`.
- Each program runs in a fresh copy of the running version's files. Store durable state (caches, sessions, pictures for `ui.image`) in the folder named by `ATTN_MODULE_FILES`; a user-run setup script can locate that folder with `attn module files <module>`.
- A version that changes only Luau files, data, or commands leaves running programs running, unless a program's `run` line or another non-Luau file mentions `luau` (in which case every `.luau` and `.luaurc` file counts). Changing `[program.<name>]` or any other file stops the program in state `changed` until the user starts it again.
- `when`: `"always"` restarts on crash (stopping in `crashed` if it crashes repeatedly). `when`: `"on-call"` spawns only while a command run is open and closes stdin when idle (never running two instances at once). `every`: `"1m"` runs periodically and cannot handle `[command]` entries.
- `every` with `when = "shown"` starts a run only while the module is shown: an app has one of its screens on screen in a tile or in the sidebar. A title-bar screen does not count, nor does a phone. A run whose time comes while the module is not shown starts as soon as it is shown, and a run already going finishes.
- On stop, attn closes stdin and terminates the process 3 seconds later; stdout lines written before exit still apply.
- On the desktop, screens read a program's state in `store.of("attn").read.value("programs", "<module>/<program>", "state")`: `stopped`, `changed`, `crashed`, or `started`.
- For `ui.image` pictures, write to a temp file in `ATTN_MODULE_FILES`, rename atomically, and only then reference the name in module data. Use a new filename when replacing an image, because attn caches a loaded picture while the screen stays shown.

## Stdout / stdin JSON protocol

Write one JSON object per line to stdout (a line over 16 MiB terminates the program):

- `{"put": ["inbox", "chats", "111"], "value": {...}}` — sets a path under a `[data.<name>]` declared without `in`. After an initial map put, put changed items individually so screens redraw only changed rows.
- `{"remove": ["inbox", "chats", "111"]}` — removes the value at that path.
- `{"changes": [{"put": [...], "value": ...}, {"remove": [...]}]}` — applies a batch atomically as one save and one screen update (on error, none applies and stderr logs why).
- `{"get": ["inbox", "chats"]}` — reads a path (including `saved = true` data across restarts). attn replies on stdin in order, seeing earlier lines: `{"got": [...], "value": ...}`, `{"got": [...]}` when absent, or `{"got": [...], "reason": "..."}` on refusal.
- `{"run": "<run id>", "outcome": "ok" | "refused" | "unknown", "reason"?: "..."}` — answers a command run (`reason` on `refused` or `unknown`).

For each command run, attn writes `{"run": "<run id>", "command": "<name>", "args": {...}}` to stdin. Answer each run once (in any order); unanswered runs end `unknown` if the program exits. attn never hands the same `run id` twice, so you can pass it as an idempotency key to external services.

Agents and users can also read and write the same data directly with `attn module data get`, `attn module data put`, and `attn module data remove` (taking a JSON array of path parts, where `allow` permits the caller) and run commands with `attn module run`.
