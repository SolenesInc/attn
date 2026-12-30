# Module surface screens

A `[screen.<name>]` with `surface = "<data>"` draws built-in UI nodes written by a module program to `[data.<data>]`, with no Luau script. See `examples/modules/kanban`.

A module surface belongs to the profile across sessions and routes actions to `[command.<name>]`. For a one-task surface tied to one session, use `attn surface open` (`attn surface guide`).

Only a program's surface lines change `[data.<data>]` (`module data put/remove`, `store.put/remove`, and program `put/remove` are refused).

## Naming data vs screen

Surface data and its screen can have different names, such as `[data.rows]` and `[screen.board]` (`surface = "rows"`) in module `notes`:

- `attn surface read notes/rows` reads the surface **data** as plain text.
- `attn surface shot notes/board` and `attn surface press notes/board ...` target the **screen** drawing (`attn tile shot <tile>` and `attn tile press <tile>` target one exact tile).

## Frame protocol

Each node is `{"id": "c1", "k": "card", "p": {...}, "c": [...]}` (unique id with no `/`, kind `k`, props `p`, children `c`). Write one frame per stdout line:

- Whole tree: `{"surface": "rows", "nodes": [...]}` (attn diffs and sends only changed nodes).
- Incremental ops: `{"surface": "rows", "ops": [...]}` in order:
  - `["add", id, parent, before, node]` (`parent = ""` for root; `before = null` appends)
  - `["set", id, props]` (`null` removes a prop)
  - `["text", id, "append" | "replace", text]`
  - `["move", id, parent, before]`
  - `["del", id]`

Valid operations in a frame apply together as one update. Invalid operations (unknown kind, cycle, duplicate id) are skipped and reported on stdin by 0-based index `op`:

```json
{"refused": {"surface": "rows", "op": 1, "id": "c9", "reason": "..."}}
```

Write `{"hello": 1}` to read `{"hello": 1, "version": <n>, "kinds": [...]}`.

## Actions

Action names in `actions` or `keys` map to `[command.<name>]` in `module.toml`; attn passes `surface`, `id`, and event fields in `args`. A dropped node stays where dropped while waiting for the command outcome.
