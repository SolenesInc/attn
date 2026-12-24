The Rust daemon now matches the Go daemon as `main` had it a few minutes before this landing. It was converted from yesterday's Go, and `main` had changed about 2,000 lines in the converted files since. Most of that moved command registrations around, which the Rust daemon already does its own way. One change in behaviour needed porting.

An arrangement is the list of desktops and tiles that the daemon sends to an app. The daemon reads it from the database first and sends it after, and the app can switch to another profile between the two. The daemon now checks which profile the app shows at the moment of sending, so an app never gets the desktops of the profile it just left.

```mermaid
sequenceDiagram
  participant App
  participant Daemon
  participant DB as Database
  Daemon->>DB: read the arrangement of profile A
  App->>Daemon: switch to profile B
  DB-->>Daemon: arrangement of A
  Note over Daemon: the app shows B now, so A's arrangement is dropped
  Daemon->>App: arrangement of B
```

No command that switches profile is converted yet, so today nothing reaches this check in the Rust daemon. It is there for when one is.

The landing also repairs the build of the Rust daemon that the Go tests run against. The Rust daemon started reading Go's database migrations, but its build recipe did not list them as an input, so the build store refused every build and `scripts/rust-target-tests.sh` failed before its first test, in CI too.
