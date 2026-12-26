# Landing no longer builds the Rust a second time when only one side changed it

While attn's gate checks a change, somebody else's change can reach `main`. `land` then puts your change on top of the new `main` and, before it pushes, can compile the Rust code of the daemon once more. That catches two changes that are each right alone and do not compile together, which broke `main` on 24 December.

It did so whenever either change touched the daemon's Rust. When only one of them did, the result is Rust that the other gate has already compiled. The second build found nothing new and still took its time: 241 seconds for a landing of Go files whose whole gate took 91 seconds, in a new worktree.

```mermaid
flowchart TD
  G["Your gate passed,<br/>and main moved meanwhile"] --> Q{"Who touched<br/>the daemon's Rust?"}
  Q -- "only you" --> P["Push"]
  Q -- "only the others" --> P
  Q -- "both" --> B["Compile the Rust again"] --> P
```

**A gap closed on the way.** The daemon is also built from the folder of the `attn` command, `cli/attn`. A change to that folder alone did not compile the daemon in the gate, so it could break the daemon on `main`. It now counts as a change to the daemon's Rust. Such a landing takes longer by one compiler check of the daemon.
