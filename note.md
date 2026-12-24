In the unshipped Rust daemon's module store, a call that only reads or sets what attn and plugins ship, such as "may this module be used" or "what was wrong with its folder", now answers at once, also while another call is reading a slow disk. Nothing you run changes: the Go daemon calls none of this.

Before, one lock covered both, so a task on a shared thread could stand behind a slow disk. Now the lock over the disk work is taken only by calls that may block, and the in-memory answers have short locks of their own.

```mermaid
flowchart LR
  disk[Calls that read or write module folders] --> store[Store lock]
  disk -- copies once, at its start --> shipped[Shipped modules and gates, short lock]
  tasks[Calls that answer from memory] --> shipped
  tasks --> found[Problems found, short lock]
```

One difference from Go: changing the set of plugin modules no longer waits for a disk call already running. That call finishes with the set it began with.
