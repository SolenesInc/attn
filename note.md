The Rust daemon's base now holds the parts that every package converted from Go will lean on. None of it ships: no app, package or release starts the Rust daemon.

What a converted package now gets from the base, each held to Go's behaviour by a test that runs both daemons on the same home:

- **Commands say what they leave out.** A command a package does not convert is registered as left out, with what a client gets instead, and the daemon will not start if a command is neither served nor left out. A registration can name the field that holds the caller's session, as twelve Go commands do.
- **SQLite opens as Go opens it.** The same pragmas, the same two SQL functions and the same migrations. A home that needs a migration written in Go is refused before anything is written, naming the migration; the Go daemon brings it up to date.
- **Panics.** The panics Go recovers are caught, and a panic that stops a job writes down that job, including in its database and file work, so the jobs package can count the attempt as Go does.
- **Private files.** Databases with their `-wal` and `-shm`, the files the daemon writes and the terminal host's folders get Go's modes. `Fs::write` takes the mode, as `os.WriteFile` does.
- **Profiles.** An app that says hello again for another profile ends what ran in the old one and stops getting its terminals.
- **Builds.** The daemon reads its version from the same patchable slot Go's tests patch.

```mermaid
flowchart LR
  pkg[converted package] --> reg[command registration]
  reg -->|served| route[socket / app / between machines]
  reg -->|left out| instead[what a client gets instead]
  pkg --> db[db: Go's pragmas, functions, migrations]
  pkg --> files[files: Go's modes]
  db & files --> job[running job carried onto their threads]
```

Two findings of the review were wrong, and tests now pin Go's actual answers: a socket scope refusal carries no refusal code, and a shell is stored as last seen and asked of a model at its start. A session whose second terminal ends while another runs, which only a plugin harness makes, is named among the parts left out, with what a client sees.
