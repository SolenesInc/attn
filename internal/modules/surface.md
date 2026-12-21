# Surface screens

A `[screen.<name>]` with `surface = "<data>"` draws a tree of built-in nodes written by a module program to `[data.<data>]`, with no Luau script. Requires `surfaces_enabled`. See `examples/modules/kanban` for a complete Python example.

Only surface lines change a surface's `[data.<data>]` (`attn module data put`, screen `store.put`/`store.remove`, and program `put`/`remove` lines are refused on it).

## Frame protocol

Each node is `{"id": "c1", "k": "card", "p": {...}, "c": [...]}`: an id unique in the surface (no `/`), its kind `k`, props `p`, and children `c` in order. Write one frame per stdout line:

- Whole tree: `{"surface": "board", "nodes": [...]}` (attn diffs and sends only changed nodes).
- Incremental ops: `{"surface": "board", "ops": [...]}` with ops in order:
  - `["add", id, parent, before, node]` (`parent = ""` for root; `before = null` appends)
  - `["set", id, props]` (`null` prop value removes it)
  - `["text", id, "append" | "replace", text]`
  - `["move", id, parent, before]`
  - `["del", id]`

Each frame reaches screens as one update. Invalid ops (unknown kind, cycle, conflicting existing id) are skipped and reported on stdin as `{"refused": {"surface": "board", "op": 2, "id": "c9", "reason": "..."}}`. Write `{"hello": 1}` to read `{"hello": 1, "version": <n>, "kinds": [...]}` with the supported kinds (`[]` while `surfaces_enabled` is off).

## Actions

Action names in a node's `actions` or `keys` props map to `[command.<name>]` entries in `module.toml`; attn includes `surface` alongside `id` and the event's fields in `args`. A dropped node stays where dropped while waiting for the command outcome.
