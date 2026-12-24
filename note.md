The Rust version of attn's daemon can now do with terminals nearly everything that the Go one can. No app and no release uses it yet, so nothing changes for anyone who runs attn.

Your terminals run in a separate program, the terminal host, so they survive when the daemon restarts. The daemon starts that host, sends it what you type, reads what your programs print, and notices when one ends. When an update brings a newer host, the daemon first tries the new one on a throwaway terminal and then moves the live terminals over. The Rust had partial copies of this. It now has all of it in one place, and the copies are gone.

```mermaid
sequenceDiagram
  participant G as Go daemon
  participant H as Terminal host
  participant R as Rust daemon
  G->>H: start a shell, type into it
  G--xH: the daemon stops
  Note over H: the shell runs on
  R->>H: find the host, read the screen
  R->>H: move to a newer host, type more
  R--xH: the daemon stops
  G->>H: find it again, and go on
```

A terminal must go on whichever daemon takes over. A new test starts terminals under one daemon's code and goes on with them under the other's, both ways, also across a change to a newer host. The screen, the scrollback, a picture and 20,000 lines of input that no program had read yet are all still there. One thing gets lost when the host changes: pictures. The Go daemon loses them as well.

The tests that the Go code had for all this now run on the Rust as well.

GitHub has too few Macs today, so this has run on Linux only. A run on a Mac follows, and what it shows will be fixed at once.

Two parts are ready, but nothing calls them yet: the move to a newer host, and reading the environment that your login shell sets up. The rest of the daemon asks for them, and it is converted later.
