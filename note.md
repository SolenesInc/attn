# Practise the change to the Rust daemon before it happens

attn's daemon is being rebuilt in Rust. On the day of the change, a home and its outposts get the new daemon through a normal update, and must be able to go back. Two commands now practise that day. Nothing changes for a person who uses attn.

**On a made-up home**, `scripts/switch-practice.sh` fills a home and two outposts with seeds, documents, asks, automations, chats and terminals. Then it changes the daemon and uses attn after every change:

```mermaid
flowchart LR
  A[Go, filled and used] --> B[Rust, used] --> C[Go again, used] --> D[Rust again, used]
  E[Go] --> F[Go] --> G[Go] --> H[Go]
  D --> I{Did the first row change anything that the second did not?}
  H --> I
  I -->|yes| J[Fault, with the table and column]
  I -->|no| K[Passed]
```

The second row is what makes the answer useful. A daemon changes many rows at any start, so only a change that Go alone does not make counts. The same walk runs again with the daemon killed at four different moments, and once with a home that systemd starts. The practice also cuts the link to an outpost and fails when anything needs a second try after the link is back. That check found a real fault of the Rust daemon on a Mac.

**On a copy of real data**, `go run ./cmd/switch-practice` does the same walk where made-up data would hide problems:

```text
$ switch-practice copy
copied 132 tables, 3216362 rows, 28 files of modules
left out 5 rows and 6410 values that hold a key, and overwrote 3 pasted keys
$ switch-practice run --go <folder> --rust <folder>
limits hold: no network, no other program of this machine, no shell, ssh, git or agent, no ~/.attn, no write to the home folder
Go, Rust, Go, Rust, killed false: done
Go, Rust, Go, Rust, killed true: done
PASS
$ switch-practice delete
```

The copy never holds attn's own keys, and it overwrites pasted ones whose form it knows. A key of an unknown form would stay in the copy. The operating system closes the daemon off from the network and the rest of the machine, and the command prints counts and names of tables, never what they hold. When a table gets a new column whose name could mean a key, the copy stops until somebody has looked at it.

Both commands need a build of each daemon, so their tests skip in the usual run. They go when the Go daemon goes.
