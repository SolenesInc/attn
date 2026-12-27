# Codex and agy chats name the server of a tool, and shared code no longer reads their formats

A call to a tool of an MCP server now reads the same in every chat whose agent
names the server. The card that waits for your OK names the server too.

| Agent | What the row held before | The row now | The card before | The card now |
|---|---|---|---|---|
| Claude | github / delete_repo | the same | Use mcp__github__delete_repo | Use github |
| Codex | github: delete_repo | github / delete_repo | Run a command | Use github |
| agy 1.5.27 | MCP Tool delete_repo | github / delete_repo | Run a command | Use github |

agy 1.5.25 names no server for other servers' tools in a form that attn can split
for certain, so only calls to attn's own tools gain the server there. OpenCode
and Pi run attn's tools inside a program of their own and report only that
program, so their rows stay as they were.

## Why

A bot sends you a message with a tool named `say`, and that call draws no row of
its own. To find it, the shared chat log looked into what the agent passed to the
call, in Codex's format and in agy's. Shared code then knew two agents by heart,
and a third agent would have failed without a word.

```mermaid
flowchart LR
  subgraph Before
    A1[Codex or agy reports a call] --> B1[Mapper] --> C1[Chat log parses each agent's format]
  end
  subgraph Now
    A2[Any agent reports a call] --> B2["Mapper asks the agent's definition: which server, which tool?"] --> C2[Chat log compares two names]
  end
```

Each agent's definition answers that question once, for the row and for the
approval of attn's own tools. attn still says yes by itself to exactly the same
calls as before.

## What keeps it so

What an agent passed to a call now has a type of its own, and the lint of the Rust
code refuses to read its text outside the crate that translates each agent's
protocol. A test holds a real report of each agent, and an agent added later fails
that test until someone writes down what it reports.
