# A change to the Go daemon no longer lands unnoticed without effect

Since 69a7bcbdd4 every build carries the Rust daemon. A branch that still changes `internal/daemon/analytics_ship.go` would have landed green and changed nothing for anybody.

`scripts/check-go-daemon-changes` runs in the landing gate and in CI. It refuses a landing that changes converted Go and not the Rust daemon, and names the files to change:

```
attn runs the Rust daemon since 69a7bcbdd4, and no build carries this Go. Make the change in rust/:
  internal/daemon/analytics_ship.go (see rust/attnd/src/home/analytics_ship.rs)
```

- Tests, generated Go and removed files still land.
- A setting or a command declared in Go still lands when the Rust that is generated from it changes too. For `cmd/attnd`, `internal/daemon` and `internal/store` that is not enough, because no generator reads them.
- `AGENTS.md` and the maintainer docs say where the daemon lives now, and that no migration is added until the Go daemon is deleted.

Replayed over the last 45 landings of Go: it refuses eleven: ten changed the daemon in Go only, one added a helper for a tool.

The check goes away with the Go daemon.
