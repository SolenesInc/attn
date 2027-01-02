# Module programs and data

A module program (`[program.<name>]`) reads and writes module data, emits events, and answers `[command.<name>]` calls.

## Lifecycle

- **New programs** auto-start on `install`, `update`, `reload`, or `undo` to a profile version (`>= 1`). Shipped plugin programs (`0`) stay stopped until `attn module start <module> [<program>]`. Unedited built-in modules (`0`) cannot run programs; fork and install a copy first.
- **Changed programs** restart when already started and an `install`, `update`, `reload`, or `undo` (to a profile version) changes `[program.<name>]` (`run`, `when`, or `every`) or any non-Luau file besides `module.toml`. Other `module.toml` edits never restart a program. `.luau` and `.luaurc` edits restart nothing unless `run` or another non-Luau file mentions `luau`. Unchanged started programs keep running. A plugin update or `restore` to `0` that changes a program stops it in state `changed` until started again.
- **Stopped programs** stay stopped across `install`, `update`, `reload`, `undo`, `restore`, and home restarts until `attn module start`. `attn module stop` closes stdin, applies stdout written before exit, and kills the process group 3 seconds later.
- **Home restarts** start every previously started program and leave stopped ones stopped.
- **Run modes**:
  - `when = "always"`: stays running at the home and restarts on crash (`crashed` after repeated crashes).
  - `when = "on-call"`: starts on a command call and closes stdin when idle (at most one process per machine).
  - `every = "<duration>"`: runs periodically at the home only; cannot handle `[command]`. Add `when = "shown"` to run only while a desktop window shows the module (tile, sidebar, chat card, or linked file in the Asks panel; not title bar, shelf, dialog, or phone). A due run starts once shown, and an active run finishes.
- **Status**: `attn module programs [<module>]` shows each machine's state, pid, and stderr log path. Screens read home state at `store.of("attn").read.value("programs", "<module>/<program>", "state")`: `stopped`, `changed`, `crashed`, or `started`.

## Files and pictures

Each process runs in a fresh copy of the running version's files. At the home, keep durable files (caches, tokens, screen pictures) in `ATTN_MODULE_FILES` (found by setup scripts via `attn module files <module>`). On an outpost, `ATTN_MODULE_FILES` starts empty and lasts only for that process.

For screen pictures, write a temp file in `ATTN_MODULE_FILES`, rename atomically, then store that relative name in module data. Use a new filename when replacing an image, because attn caches loaded pictures while a screen stays shown. Outpost processes cannot supply `ui.image` pictures (which read only the home's folder).

## Outposts

- A program can have one process per machine, with separate memory on each. Module data lives at the home, shared across machines.
- **Where a command runs:** by default, attn checks the machine of every `file` and `folder` in `args` and the calling tile's `subject`. With no files or folders, the command runs at the home. With all on one machine, it runs there. With values on different machines, attn refuses the call before starting the program. Override this with `where` on `[command.<name>]`: `"home"` (for commands that only store or display values), `"subject"`, or `"args.<field>"`. Nothing is copied. Open `path` only on the machine running the command, and pass values from other machines on as they are.
- An outpost process starts on the first call routed there while started at the home; its executable (such as `python3`) must exist on the outpost.
- If the link drops, the outpost keeps the process, its memory, and open runs alive (stdin stays open; stdout pauses and blocks if full; new calls fail immediately as `refused`). On reconnect, lines resume once both ways and open runs get their answers.
- An outpost process ends when stopped, when its files change, when the outpost leaves or is removed, or when attn restarts on either machine (`on-call` also ends when idle). Exit or a stop while offline (unread lines dropped) ends open runs `unknown`. Only the next call starts it again.

## Stdout and stdin JSON protocol

Write one JSON object per line to stdout (a line over 16 MiB ends the program):

- `{"put": ["inbox", "chats", "111"], "value": {...}}` — sets a path under `[data.<name>]`. After an initial map put, put changed items individually so screens redraw only changed rows.
- `{"remove": ["inbox", "chats", "111"]}` — deletes that path.
- `{"changes": [{"put": [...], "value": ...}, {"remove": [...]}]}` — applies a batch atomically as one save and screen update (on error, none applies; stderr logs why).
- `{"get": ["inbox", "chats"]}` — reads a path (including `saved = true` data across restarts). attn replies on stdin in order: `{"got": [...], "value": ...}`, `{"got": [...]}` when absent, or `{"got": [...], "reason": "..."}` on refusal. A command call may arrive before the reply.
- `{"event": "<name>", "value"?: ..., "tile"?: "<id>"}` — emits a declared event.
- `{"run": "<run id>", "outcome": "ok" | "refused" | "unknown", "result"?: ..., "reason"?: "..."}` — answers a command run (`result` on `ok` matching the declared type; `reason` on `refused` or `unknown`).

For each command call, attn writes `{"run": "<run id>", "command": "<name>", "args": {...}, "tile"?: {"id": "...", "subject"?: ...}}` to stdin (`tile` is set for tiles, linked-file ask panels, and `attn tile call`; absent for `attn module run`; `tile.id` is opaque and changes if the tile moves desktops). Answer each run once in any order; unanswered runs end `unknown` on exit. Unless `read_only = true`, attn saves the run and never sends a `run` id twice (idempotency key): repeats on the same command wait or replay, and reuse on another command or module is refused. Once a `read_only` run ends, its id can run again.

A module's programs can always write its non-surface data. People and agents can also read and write non-surface data with `attn module data get`, `attn module data put`, and `attn module data remove`, and call commands with `attn module run`.

## Command arguments and results

A `[command.<name>]` sets one of `program`, `screen`, or `data`. This section covers `program` commands (see `attn module guide` for `screen` and `data` commands). `args` maps field names to types, and `result` is a type: `"string"`, `"integer"`, `"number"`, `"boolean"`, `"file"`, `"folder"`, a list (`["string"]`), or an object (`{ field = "string" }`). In `args`, a field can also take `"data.<name>"` to pick an item key from a `[data.<name>]` with `list`. Suffix a field name with `?` to mark it optional:

```toml
[command.compare]
program = "worker"
args = { left = "file", right = "file", "label?" = "string" }
result = { clip = "file" }

[command.show]
program = "worker"
where = "home"
args = { clips = ["file"] }
```

- Mismatched `args`, missing paths, or wrong kinds (such as a folder for `"file"`) are refused before calling the program. Without `args`, any object is accepted.
- For `"file"` and `"folder"`, callers pass a relative or full path (`'{"left": "a.mp4"}'` or `attn module open files browser --subject .`), and screens pass values from attn as they are (`attn.run("compare", { left = attn.subject() })`). The program receives an object whose `path` it opens on the machine running the command (see Outposts). Pass any file or folder value on as it is to data, results, events, or screens (`ui.video({ key = "left", file = item.left })`).
- For a new file or folder in a typed `result` or `event`, return its absolute path string and attn records where it lives. In untyped `put` or `changes`, write `{"attn": "file", "path": "/..."}` or `{"attn": "folder", "path": "/..."}`.
- A mismatched `result` on `ok` ends the run `unknown` with no result. Undeclared `result` values are dropped.
- Set `read_only = true` when a command changes nothing outside the module's own screens (so agents can run it in `attn_record` and attn skips saving its run id). Leave it false for any other change, such as writing user files.

## Events

Declare each event with its optional `value` type:

```toml
[event.selected]
value = { file = "file" }
```

`attn tile wait <tile> selected` waits for the next event and prints its value. Set `tile` (from `tile.id`) to target one tile, or omit it to notify every tile showing the module. attn does not save events, so pair them with a `read_only` command.

## Read the garden

Run `attn` with `--json` and `--profile "$ATTN_MODULE_PROFILE"` (attn puts itself first on `PATH` at the home and on outposts):

```sh
attn seed search "login timeout" --profile "$ATTN_MODULE_PROFILE" --json
```

attn does not push seed changes to programs; poll (for example with `every`) when you need fresh data.
