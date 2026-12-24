Nothing changes for a user yet: the running daemon still keeps its data with Go. This is the first part of the same store written in Rust, and the rest of the daemon's data code will be built on it.

attn keeps its data in up to three SQLite files. `home.db` holds what belongs to the home. `mirror.db` is on an outpost only, and holds the copies that its home sent. `machine.db` holds what belongs to one computer. The new crate, `rust/attn-store`, works with all three as one store.

One thread does every write, so writes happen in the order they were asked for. Sixteen other threads read. The store's lock keeps the meaning it has in Go: a change is saved first, then the store's memory is updated, and only then can the next caller look. So nobody hears of a change that the store does not know yet.

```mermaid
flowchart LR
  subgraph callers[Rest of the daemon]
    w[A change]
    r[A read]
    b[A long read, such as a snapshot]
  end
  w --> W[One writer thread]
  r --> R[8 readers, wait for the lock]
  b --> S[8 readers, never wait for it]
  W --> L{{Store's lock}}
  R --> L
  L --> H[(home.db)]
  L --> M[(mirror.db)]
  S --> H
  S --> M
  W --> C[(machine.db)]
```

What it can do today: settings, the copies that an outpost holds, when each session's turn opened and settled, what sessions cost, a snapshot of a whole home, and events that must be recorded only once, such as a change to a seed's file.

One thing differs from Go. In Go, a write that takes no lock can run at the same moment as another write. Here it waits its turn on the writer thread. It still does not wait for reads.

To compare the two stores, a test sends the same 6,000 made-up calls to both and compares each answer, each announcement and each row. They agree.

The tests ran on Linux only. GitHub had no free Mac today: the Mac run was cancelled before a machine picked it up. Another one follows for the landed commit, and whatever it shows is fixed then. No app or release contains this code.
