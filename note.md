Landings no longer queue for each other's Rust builds while the machine has memory to spare.

For a few hours only one Rust build could run on a machine at a time, because four at once had overloaded ai-sandbox. That was too strict. On oma, a machine with 24 cores, one landing spent 576 of its 759 seconds waiting, while the build ahead of it kept about one core busy.

```mermaid
flowchart TD
  A[a Rust build starts] --> F[takes the lock of its own folder]
  F --> M{24 GB of memory available?}
  M -->|yes| R[builds at once]
  M -->|no| T[waits for its turn]
  T --> R
```

The largest build takes 9.5 to 11 GB, so 24 GB leaves room for two. Each build folder still takes one build at a time: one for the landings' clippy, one for their tests, and one for the test daemon that agents build by hand. So at most three of these run at once. Memory is checked only when a build starts.
