The Rust store can now keep every feature's data: asks, automations, inbox and notifications, delegations and seed waits, crew and bots, machines and phones, pull request watches, jobs, artifacts, attachments, secrets and analytics. The one use so far is the unshipped Rust daemon's warning that the event log is held open. No app, package or release contains any of it, and the Go daemon never calls it.

This landed on the Linux gate. GitHub did not pick up the Mac job in time; a Mac run of the landed commit follows.

The attn daemon is being converted from Go to Rust one part at a time. Each part must answer as the Go code does before anything depends on it. Three checks hold this:

```mermaid
flowchart LR
  G[Go store] -->|prints expected answers| S[scenes]
  S --> R[Rust store]
  C[comparer: 30,000 made-up calls, two profiles] --> G
  C --> R
```

The scenes are written stories that Go plays first; the Rust must give the same answers, events and rows. The comparer then sends both stores the same random calls and compares everything. A reader who had not written the code also read each file beside its Go.

What differs on purpose or is not converted is listed in `rust/attn-store/LEFT_OUT.md`. Two things to know when the daemon uses this: a pull request watch records its head time in UTC where Go used the machine's own zone (the same moment), and the locks the Go daemon holds around attachments, garden roles and update runs belong to the daemon's conversion, not the store.
