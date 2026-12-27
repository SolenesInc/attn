# New attn tools are written in Blood

attn's own tools, generators and checks are now written in Blood, not Go. The rule is in `AGENTS.md`, and the landing gate holds it: a landing that adds a Go program is refused before anything is built.

```text
This landing adds Go programs:
  cmd/example-tool
Write a new tool, generator or check in Blood, in blood/<name>/ (AGENTS.md).
When Blood cannot do what the program needs, say what in a line of the commit message:
  Go-Program-Added: <what Blood lacks>
```

```mermaid
flowchart TD
  landing["a landing"] --> q1{"adds a folder with<br/>a Go program?"}
  q1 -->|no| pass["goes on"]
  q1 -->|yes| q2{"only moved from<br/>another folder?"}
  q2 -->|yes| pass
  q2 -->|no| q3{"commit says what<br/>Blood lacks?"}
  q3 -->|yes| pass
  q3 -->|no| stop["refused"]
```

The Go tools that exist stay as they are. When one needs a rewrite, it moves to Blood instead. Two have moved so far: `wsctl` and `surfacegen`.
