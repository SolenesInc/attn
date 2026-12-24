# The job queue, supervision and machine packages in Rust

Ten more Go packages have a Rust version: `jobs`, `courier`, `procreap`, `machinevitals`, `machinehealth`, `daemonctl`, `supervise`, `diag`, `statetrace` and `analytics`. They live in the new crate `rust/attn-machine`. Nothing that ships runs any of it: the Go daemon is unchanged.

```mermaid
flowchart TD
  rt[attn-rt: clock, tasks, files] --> foundation[attn-foundation: config, launchenv]
  foundation --> machine[attn-machine: the ten packages]
  machine -->|daemonctl, diag| attnd[Rust attnd, unshipped]
  machine -.->|the rest, phases 2 and 3 of s-ybcemz| later[daemon features still to convert]
```

The Rust `attnd` drops its own partial copies of `daemonctl` and the diagnostics page. Its `/debug/vars` now names the terminal hosts. With one shell open:

```
"sessions": 1, "tasks": 13, "workers": 4,
"worker_pids": { "aa0edabe-…": 2956436 }
```

`rust/attn-machine/LEFT_OUT.md` lists what each package leaves out, such as Go's profiles, and what happens in its place.
