## Why

- OpenCode MCP and CLI caller lookups made an unbounded HTTP `GET /api/session/{id}` even for conversations already held locally, and cold server startup blocked every caller behind up to 3s of model warm-up while holding `ensureMu`.
- Followed views watched the entire recursive directory tree under a view folder, risking inotify exhaustion on Linux and waking reloads on unrelated file churn.

## What changed

- **OpenCode caller resolution (`internal/harness/internal/opencode/caller.go`, `events.go`):** check `localCaller` (view and session holder) first so held conversations resolve with zero HTTP calls; for child conversations, stop `rootOf` at the first held ancestor under a `serverCallLimit` timeout derived from `r.host.Life().Context()`.
- **OpenCode model warm-up (`internal/harness/internal/opencode/server.go`, `harness.go`):** move `r.warm` out of `await()` into `Models()`, warming each server generation once outside `ensureMu` while holding `s.calls` so concurrent `Models()` callers share completion and cold launches/history/one-shots skip warm-up.
- **Scoped followed-view watching (`internal/notebook/watch_folder.go`, `watch_file_darwin.go`, `watch_other.go`, `internal/daemon/view_follow.go`, `fs_watch.go`, `kept_views.go`, `commands_view.go`):** replace recursive tree watching on followed folders with scoped watches covering the folder, symlink targets, `view.md`, and referenced view files (including missing ancestors), updating watched files on reload and filtering unrelated events before debounce.

## Verification

- `make lint-go` (staticcheck, lifetimelint, daemonlint, remotepathlint, buslint, testlint, harnesslint) and `GOOS=linux go vet ./internal/notebook`: pass.
- `./scripts/test-go.sh --packages -race -count=1 ./internal/harness/internal/opencode ./internal/notebook`: pass.
- `./scripts/test-go.sh --packages -race -count=1 -run "TestViewFollow|TestKeptView|TestOpenCode" ./internal/daemon`: pass.
- Independent cross-provider review by Claude Opus 5.5 (`effort: high`): verified warm-up, caller lookup, and macOS/Linux folder watcher clean; removed the unnecessary `s.roots` cache flagged in review.
