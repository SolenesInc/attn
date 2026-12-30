The next step towards **attnsync** as attn's own sync of the Notebook: the home can move to another machine while somebody keeps writing there. Only attn's tests use attnsync so far. Real Notebooks still sync with the Go program, and nothing changes for anybody who runs attn.

A home may give up its role only at a state that the next home has in full. With somebody writing at the next home, that moment kept slipping away, and the move ended after five minutes without moving. Now the home takes nothing new while it waits:

```mermaid
sequenceDiagram
  participant H as Home, waits to give up its role
  participant N as Next home, somebody writes
  N->>H: I have state 823
  N->>H: and here is a new edit
  H->>N: not now
  Note over H: still at 823, gives up its role
  Note over N: becomes the home, and has the edit already
```

Measured on copies of a Notebook with 36,000 files, 20 moves for each line. The time is how long the home waited, at the longest:

| Somebody writes at the next home | Before | Now |
|---|---|---|
| not at all | 2.2 s | 1.3 s |
| every second | 300 s, and the move ended | 2.6 s |
| at random, every second on average | 50.6 s | 2.8 s |
| every 5 seconds | 0.7 s | 1.4 s |

This table corrects the one in the landing note of attnsync 07eb28f, which called two of the older times "not measured".

The change here is only the version of the engine that attn builds with.
