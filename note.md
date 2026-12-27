A button in a module now works while the module's program starts again.

A module can have a program that runs all the time and answers its commands: the
file browser example has one that lists a folder. When somebody changes such a
program, or stops and starts it, attn ends the old process first and starts the
new one after it, so that two never run at once. The old process gets up to 3
seconds to end. Until now, a command that came in that gap was refused:

```text
program files of files, which runs command look, is not running
```

A person saw that after a press in the module's screen, and an agent after
`attn module run` or `attn tile call`. Now the command waits for the old process
to end, and the new one answers it.

```mermaid
sequenceDiagram
    participant P as Person or agent
    participant A as attn
    participant O as Old process
    participant N as New process
    A->>O: end
    P->>A: command
    Note over A: before: refused here
    O-->>A: ended
    A->>N: start
    A->>N: command
    N-->>P: answer
```

A program that somebody stopped, or that crashed, still refuses its commands: a
command never starts it. If its process is still ending, the refusal comes once
it has ended. A command stops waiting when its caller goes away.
