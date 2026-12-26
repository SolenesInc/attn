# Closing an agent no longer puts a Lua error in the sidebar

When the sidebar was behind on its drawing and an agent closed, attn could show
`rules.luau:62: attempt to index nil with 'id'` above the list. The Sessions
module was fine: attn called its `row` function with no session. A module you
wrote yourself could get the same error from `row` or `head`.

A screen that has used up its drawing time keeps its last drawing until it gets
a turn again. That drawing still held the closed agent's row, and attn built
the row again:

```mermaid
sequenceDiagram
    participant D as Module data
    participant L as The list
    participant K as Kept drawing
    participant R as row(session)
    D->>L: session s03 is gone
    Note over L: before: s03 stays until its turn to be placed
    K->>R: before: build row s03 again, session = nil, error
    Note over L: now: s03 leaves the list at once
    K-->>K: now: draws nothing for s03
```

The same case with the shipped Sessions module, 40 agents, the sidebar past its
drawing time, and agent `s03` closed:

| | The script raised |
|---|---|
| Before | `rules.luau:62: attempt to index nil with 'id'`, from `rules.luau:80`, `row.luau:50`, `sessions.luau:187`, `@attn/store:113` |
| Now | nothing |

Two more gaps of the same kind are closed. A section's `head` is no longer
called once the section is empty, and `list:items()` has no nil in it when a
handler reads it right after removing an item.

An error from a handler, `row` or `order` still stays above the screen until you
dismiss it or the script starts again, as before.
