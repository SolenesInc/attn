attn's tests can now move the home with **attnsync**, the sync engine inside the daemon, and CI runs every test of the Notebook sync and of the home move with it on Linux and macOS. Nothing changes for anybody who runs attn: real Notebooks still sync with the Go program.

In a home move, one machine stops being the home of the Notebook and another one takes over. At no moment may two machines both be the home, or a text could be lost. attnsync keeps that rule in three steps:

```mermaid
sequenceDiagram
  participant H as Old home
  participant T as New home
  H->>T: sends the last files
  Note over H: freezes: takes no more changes
  H->>T: what it had, as a fingerprint
  Note over T: compares it with its own copy
  T->>T: becomes the home
  T->>H: the move is done
  Note over H: is an outpost now
```

The old home freezes only once the other machine has everything. If the fingerprint does not match, the new home refuses, and the old one goes on as the home.

What a person writes during the move stays. For example, somebody saves a note on the old home just after it froze. The note stays on that disk, and goes to the new home as soon as the old one is connected again as an outpost.

If a daemon is killed at any step, nothing has to be repaired. At its next start it asks which machine is the home, and gives its own record that role.

A move may begin while files are still on their way. It waits up to 5 minutes for them. After that it ends, says why, and the home stays where it was. At this point that also happens when somebody writes on the other machine every second; the next version of the engine removes that.
