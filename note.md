Speed up Go test infrastructure and gate real-Claude stack tests behind `//go:build realclaude`:
- `internal/buildinfo`: add fixed 4096-byte `.noptrdata` `overrideSlot` (XOR-masked 32-byte magic in `Patch`, length-prefixed binary framing, zero `encoding/json` import, single `uint32` load when unpatched) applied in `init()` before computing `Dirty`.
- `internal/testworld`: replace dynamic `go build ./cmd/attnd` + `rust-cli.sh` spawns in `buildPair` (110–115 re-links per CI run) with `buildinfo.Patch` + `fakeagent.WriteExecutable` (holding `ForkLock` to avoid `ETXTBSY`, `/usr/bin/codesign --force --sign -` on darwin), serialized per output dir via `sync.OnceValues`. Skip the unused build in `cmd/attnd/home_update_stack_test.go` (`compile-failure`).
- `internal/testworld/binary_version.go`: use `os.Link` in `replaceFileErr` with a per-process `EXDEV` local link cache (`processDir/bin/linkcache`, keyed by path/size/mtime) and `cp --reflink=auto` (Linux) / `cp -c` fallback, cleaning up stale `.new` files after POSIX same-inode rename.
- `cmd/attnd/home_id_stack_test.go`: eliminate `AttnBinaryFromCommit("90dd08587")` (`127.4s → 7.42s`, 17.2× faster) by rewinding the paired outpost's `enrollment.json`, `notebook-sync/state.json`, and `copied_from` (via `store.AdoptCopySource`) to the exact pre-home-id on-disk format and booting `current` outpost-first; deleted unused `AttnBinaryFromCommit`.
- `internal/fakeagent` + `internal/testworld` + `internal/daemon/world_test.go`: exit `codexAppServer` on control-socket EOF and half-close write (`CloseWrite`) via `Kit.StopCodexServers()` at the top of `Stack.reap()` (and before `ptyhost.ReapDataDir` in wire PTY-host mode) so teardown stops burning `TERMINATE_TIMEOUT = 10s`.
- `internal/daemon/notebook_sync.go` & `websocket.go`: add `ATTN_HARNESS_DATA_DIR`-gated duration overrides (`ATTN_HARNESS_NOTEBOOK_WATCH_DELAY=20ms`, `ATTN_HARNESS_NOTEBOOK_PROGRESS_INTERVAL=20ms` in `testworld.World`, and `ATTN_HARNESS_WS_WRITE_TIMEOUT=200ms` in `TestAnAppTheHomeDropsIsClosedOnTheMachineThatRelaysIt`: `30.95s → 1.20s`, 25.8× faster).
- Gate the 23 real-Claude tests behind `//go:build realclaude` (6 files + split `TestARealWaitingClaudeOnAnOutpostCompactsClosesAndResumesOnSeedMailWithItsConversation` into `claude_compact_outpost_real_stack_test.go`, keeping the 5 fake-mod tests always-on).
- Add `t.Parallel()` to 344 safe top-level tests across `cmd/attnd`, `internal/ptybackend`, `cmd/attn-ingest`, and `scripts/test-history` (keeping `t.Setenv`, `Setrlimit`, `ReadMemStats`, perf, and re-exec helper tests serial).

Verified:
- All 6 `cmd/attnd` shards (`attn-1..attn-6`): 508/508 passed (`32.5s`, `37.9s`, `53.3s`, `44.4s`, `26.6s`, `35.3s` — down from `1,324.1s` CI sum)
- `TestAHomeIDOutlivesTheDaemonThatRanTheHome`: `7.42s` (was `127.4s`)
- `TestAnAppTheHomeDropsIsClosedOnTheMachineThatRelaysIt`: `1.20s` (was `30.95s`); `-race` passed (`5.79s` combined with `TestAnOutpostCodexServerStops...`)
- `internal/ptybackend` (`16.28s`, was `31.8s`), `cmd/attn-ingest` (`0.84s`), `scripts/test-history` (`3.33s`), `internal/testworld` (`0.07s`)
- `go test -tags realclaude -c -o /dev/null ./cmd/attnd` compiles cleanly
- `make lint-go` (staticcheck, lifetimelint, daemonlint, remotepathlint, buslint, testlint, harnesslint) passed
