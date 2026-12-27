Fewer landings compile the Rust a second time before they are pushed.

When `main` moves while a landing is being checked, the landing gets a second, shorter check. If both sides touched Rust, that check runs clippy over the whole Rust workspace again. It also did so for files that clippy never opens. One landing that changed a single shell script paid 6 minutes for it.

```mermaid
flowchart LR
  A[main moved during the check] --> B{did both sides change something that clippy reads?}
  B -->|yes| C[run clippy again]
  B -->|no| D[push]
```

The list comes from what one clippy really read, not from folder names. A path that is not on it counts as read. The old rule also missed four paths that the check does read, such as the file that names the compiler version. Those now count too.

The first check of a landing now follows the same list.

The gain is small: of 507 commits in three days that the old rule counted, 24 no longer count. The others really change what clippy reads.
