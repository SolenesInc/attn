# The Rust daemon reads YAML one way, not two

Nothing a person can see changes. This is part of rewriting attn's background program from Go to Rust, and nothing runs it yet.

attn reads YAML in two places: the definition of an automation, which a person or an agent writes, and the list of commands that ships inside attn. Go uses one library for both. In Rust each had its own copy of that library's finer rules: how a value without quotes becomes a number or a date, how one block takes over the fields of another, and what each refusal says.

Two copies drift. A mistake in how nested blocks combine was in one copy only, and it would have given an automation another name than its definition said. Now both use one reader, and each side only names its own fields.

```mermaid
flowchart LR
  A[Automation definition] --> Y[One YAML reader]
  C[attn's command list] --> Y
  Y --> AT[Automation]
  Y --> CT[Commands]
```

The shared reader is also closer to Go than either copy. A definition followed by a broken line is refused now, as in Go, where the Rust silently ignored the rest. Out of 60,019 damaged definitions, the two languages answered 1,212 differently before and 60 now. What is left is the wording of a refusal, or which of several mistakes is named first.
