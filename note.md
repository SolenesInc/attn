Removing an instance no longer stops halfway because a host was already ending. And a `gh` command that attn stops always reports the same error, however busy the machine is. Both showed up as tests that failed now and then in the landing gate, and both were faults in attn itself.

**Hosts that end while they are asked to.** `attn instance clean` asks each host process, the ones that hold terminals and the ones that run agents, to shut down. A host that was already ending closes its socket instead of answering, a moment before its process is gone. attn took the closed socket as "this process cannot be confirmed as ours, left running" and refused to remove the instance. Now it waits for the process to end and counts it as gone.

```mermaid
sequenceDiagram
  participant C as instance clean
  participant H as host, already ending
  C->>H: who are you, shut down
  H--xC: socket closes
  Note over C: before: "unidentified", removal refused
  H-->>H: process ends
  Note over C: now: waits for the end, "already gone"
```

A process that lives on, or that answers as somebody else, is still left alone. The price is that a terminal host's old record whose process number now belongs to another program takes up to five seconds longer to report.

**A `gh` stopped while it starts.** attn starts programs on a separate thread, and the program can already run before that thread reports back. When the call was cancelled in that gap, attn killed the program as it should, but said "context canceled" instead of "signal: killed". Now it says "signal: killed" in both cases. Waiting for the thread instead was no option, because a program can lie on a disk that never answers.
