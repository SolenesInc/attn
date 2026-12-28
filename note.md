`make install` no longer fails when a build folder is cleaned up while the install is still running.

An install builds the terminal host (`attn-pty-host`, the program that keeps your terminals alive) first, then the app, and copies both at the end. The host waited in Cargo's build folder for those minutes. mbx, the tool that shares compiled code between checkouts, owns that folder and may empty it as soon as a build is over. On 28 December a Mac had less than 100 GB free, mbx emptied the folder one minute after the build, and the install stopped seven minutes later:

```
cp: cannot stat 'pty-host/target/release/attn-pty-host': No such file or directory
make: *** [install] Error 1
```

Now the host leaves the build folder at once and waits in `dist/pty-host`, which mbx does not own:

```mermaid
flowchart LR
  build[Build the terminal host] --> target[Cargo's build folder]
  target -->|copied at once| dist[dist/pty-host]
  mbx[mbx cleanup] -.->|may empty| target
  dist -->|minutes later| install[Installed app]
```

The host now comes from the same build store as the daemon, so an install reuses a host that another checkout already built. The store is stricter than a plain Cargo build: it refuses a build that reads a variable such as `CC` that its recipe does not declare, as it already does for the daemon.

The app and its helper programs still wait in the build folder. For them, this relies on the newer mbx, which keeps a folder for an hour after its last use.
