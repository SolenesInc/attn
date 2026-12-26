# Module programs and data

A module program is a home-machine process declared under `[program.<name>]` that writes module data and handles `[command.<name>]` calls.

## Lifecycle and files

- Only the user starts a program, from outside an agent session: with `attn module start <module>`, or **Start** above the module's screen. `attn module stop <module>` stops its programs until the user starts them again. `attn module programs` lists each program's state and stderr log path.
- Each program runs in a fresh copy of the running version's files. Store durable state (caches, sessions, pictures its screens draw) in the folder named by `ATTN_MODULE_FILES`; a user-run setup script can locate that folder with `attn module files <module>`.
- A version that changes only Luau files or data leaves running programs running, unless a program's `run` line or another non-Luau file mentions `luau` (in which case every `.luau` and `.luaurc` file counts). Changing `[program.<name>]` or any other file changes the program. So does letting one of its commands do more unasked: another `effect`, a caller added to `allow`, or a new command that is not an `act` for `person` alone. attn compares files and declarations: it cannot tell what code does.
- A changed program that the user had started stops. What happens next depends on where the change came from:
  - **The user's push, from a shell outside an agent session (a shell in attn counts),** starts it again at once on the new files, on the home's machine, also when someone else wrote them: the push is the user's consent. To push without running them, the user first runs `attn module stop <module>`.
  - **Any other change** leaves it `changed` until the user starts it: a push from an agent session, also one the user typed there, a save in the module's folder, or an undo. A version that brings back what the user started runs the program again.
- A new program, or one that was stopped or `changed` before the push, waits for the user's start after any push.
- `when`: `"always"` restarts on crash (stopping in `crashed` if it crashes repeatedly). `when`: `"on-call"` spawns only while a command run is open and closes stdin when idle (never running two instances at once). `every`: `"1m"` runs periodically and cannot handle `[command]` entries.
- With `every` and `when = "shown"`, a run whose time comes while no tile or sidebar shows the module starts as soon as one does, and a run already going finishes.
- On stop, attn closes stdin and terminates the process 3 seconds later; stdout lines written before exit still apply.
- Screens read a program's state in `store.of("attn").read.value("programs", "<module>/<program>", "state")`: `stopped`, `changed`, `crashed`, or `started`.
- For a screen's pictures, write to a temp file in `ATTN_MODULE_FILES`, rename atomically, and only then reference the name in module data. Use a new filename when replacing an image, because attn caches a loaded picture while the screen stays shown.

## Stdout / stdin JSON protocol

Write one JSON object per line to stdout (a line over 16 MiB terminates the program):

- `{"put": ["inbox", "chats", "111"], "value": {...}}` — sets a path under a `[data.<name>]` declared without `in`. After an initial map put, put changed items individually so screens redraw only changed rows.
- `{"remove": ["inbox", "chats", "111"]}` — removes the value at that path.
- `{"changes": [{"put": [...], "value": ...}, {"remove": [...]}]}` — applies a batch atomically as one save and one screen update (on error, none applies and stderr logs why).
- `{"get": ["inbox", "chats"]}` — reads a path (including `saved = true` data across restarts). attn replies on stdin in order, seeing earlier lines: `{"got": [...], "value": ...}`, `{"got": [...]}` when absent, or `{"got": [...], "reason": "..."}` on refusal. A command run can arrive before the reply: keep it until then.
- `{"event": "<name>", "value"?: ..., "tile"?: "<id>"}` — says that an event happened (see Events).
- `{"run": "<run id>", "outcome": "ok" | "refused" | "unknown", "result"?: ..., "reason"?: "..."}` — answers a command run (`result` on `ok`, of the type the command declares; `reason` on `refused` or `unknown`).

For each command run, attn writes `{"run": "<run id>", "command": "<name>", "args": {...}, "tile"?: {"id": "...", "subject"?: ...}}` to stdin; `tile` is the module's tile whose screen ran it or that `attn tile call` named; a run from `attn module run` has none. Its `id` is opaque: `attn tile` commands take it, and it changes when the tile moves to another desktop. Answer each run once (in any order); unanswered runs end `unknown` if the program exits. attn saves each `record` or `act` run with its result and never hands its `run id` out twice, so you can pass it as an idempotency key to external services. A `read` run is not saved, and the same id reads again.

Agents and users can also read and write the same data directly with `attn module data get`, `attn module data put`, and `attn module data remove` (taking a JSON array of path parts, where `allow` permits the caller) and run commands with `attn module run`.

## Command arguments and results

In `[command.<name>]`, `args` is a table of names to types, and `result` a type. A type is `"string"`, `"integer"`, `"number"`, `"boolean"`, a list such as `["string"]`, or a table; a name ending in `?` may be left out:

```toml
args   = { text = "string", "limit?" = "integer" }
result = [{ id = "string", title = "string" }]
```

- attn refuses arguments that do not match, naming the field, before the program sees them. Without `args`, a command takes any object.
- An `ok` answer whose `result` does not match ends the run `unknown`, and the caller gets the field's name but no result. A `result` the command does not declare is dropped.
- A `read` may change only what the module's own screens show, such as the selected row: screens run it without a press, as on a scroll, and agents run it without asking the user. Any other change, such as to the user's file, makes it a `record` or an `act`.

## Events

Declare each event, with the type of its `value` if it has one:

```toml
[event.selected]
value = { path = "string" }
```

`attn tile wait <tile> selected` waits for it and prints the value. With `tile`, a run's tile `id`, the event is about that tile alone; without it, about every tile of the profile that shows the module. attn saves no event, so give the current value a `read` command too.
