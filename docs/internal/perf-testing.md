# Performance testing

Wall-clock timing cannot gate a landing on a loaded machine. The only landing
gate is `TestEveryCommandStartsWithoutPayingForInitItNeverUses`
(`cmd/attnd/cli_start_stack_test.go`, which holds the current
`maxPackageInitAllocs` receipt). Raise that limit only when you can name what
the extra init work buys, and record the new measurement on the constant. For
other performance checks, see `.agents/skills/verify-perf/SKILL.md`.

## Tool index

Pass `--help` to any script for flags and output fields.

| Surface | Command | Notes |
| --- | --- | --- |
| Go microbenchmarks | `go test -run '^$' -bench . -benchmem ./internal/daemon/ ./internal/transcript/` | Compare `allocs/op`; compare `ns/op` only on the same machine. |
| App gates (macOS) | `ATTN_HARNESS_INSTANCE=<name> node app/scripts/real-app-harness/scenario-perf-gates.mjs` | Uses `proc_pid_rusage`; compare retired instructions when CPU core placement differs. Real Mac only; from another machine, see below. |
| Terminal streaming | `ATTN_HARNESS_INSTANCE=<name> pnpm --dir app run real-app:scenario-perf-pty-stream -- --workload drawn\|hidden\|unmounted` | Add `--profile-dir` / `--pprof-port` for profiles (not for baselines). |
| Real-app memory | `pnpm --dir app run real-app:scenario-perf-{baseline,cold-warm,leak-soak}` | `cold-warm` and `leak-soak` wipe their instance; use `INSTANCE=perf`. Pass `--record-baseline` only for intentional footprint changes. |
| Garden push / read | `go run ./scripts/gardenpushperf` / `go run ./scripts/gardenreadperf` | Run in a production-copy instance's env with `-vars http://127.0.0.1:<port>/debug/vars`. |
| Go daemon beside Rust daemon | `go run ./scripts/daemonperf -go <attnd> -rust <attnd> -attn <attn> -pty-host <host>` | Builds nothing. Runs both on the same made-up homes; idle CPU and wake-ups, memory, latency, start, size. Over 6 hours whole, about 3 with `-concurrent`, which halves idle and memory; `-measures`, `-idle-window` and `-light-use` shorten it, `-table <dir>` reprints. Run on an idle machine. |
| Session facts | `go run ./scripts/sessionfactperf -vars http://127.0.0.1:<port>/debug/vars -n 10` | For before/after, profile `/debug/pprof/profile` and `/debug/pprof/allocs` (`projectSessionStateChanged`); worktree sweeps add idle noise. |
| Shared PTY host | `bash scripts/measure-pty-host.sh <host-bin> <name>` | See `pty-host/AGENTS.md`. |
| App over a real link to a remote home | `node app/scripts/real-app-harness/remote-home-traffic.mjs` | Bytes from `scripts/wirecount` as the daemon's ssh ProxyCommand. |
| Module screens and surfaces | `cargo run --release -p attn-tile --example measure -- [frames\|hostile\|twenty\|desktop\|ops\|hidden\|list\|shipped\|nested\|surface\|cards] [--reps N]` | Windowless runtime; receipts live on `native/crates/attn-tile/src/fences.rs`. |
| Land / CI cost | `scripts/measure-verification-cost.py [--runs 1 land]` | Uses `/tmp/attn-verification-cost.lock`; runs in an isolated scratch clone. |

## Run the app gates on the MacBook from another machine

The app gates measure only on a real Mac, because macOS VM numbers are not
representative ([macOS VM](macos-vm.md)). Run them over an attn terminal; the
gates keep the parked launch so the app never takes focus.

1. Open a shell in the Mac's attn clone with
   `attn terminal open --host <mac> --cwd <clone>` ([macOS VM](macos-vm.md)). If
   the Mac is asleep or unreachable, wait for it; do not wake it.
2. Build with `ATTN_APP_CARGO_PROFILE=release` (the default `fast` profile uses
   `opt-level = 0`) and run the gates under `caffeinate -i`:

   ```sh
   git fetch origin main && git worktree add --detach ../attn--perf-gates <commit>
   cd ../attn--perf-gates && pnpm --dir app install --frozen-lockfile
   caffeinate -i env ATTN_APP_CARGO_PROFILE=release make install INSTANCE=perfgate
   caffeinate -i env ATTN_HARNESS_INSTANCE=perfgate node app/scripts/real-app-harness/scenario-perf-gates.mjs \
     --workloads idle1,quiet4,rest,stream,launch
   ```

3. Read one `{"type":"summary"}` line per workload (`runs.jsonl` and rest
   samples live in the artifacts folder named by `ATTN_VERDICT`).
4. In `rest`, `metalHeapPurge` excludes Apple's Metal post-launch heap purge
   (`AGX::Device::purgeDevice` → `AGX::Heap::shrink`, observed in 1 of 5 samples
   on 2026-12-04). Any other `timer` sample warrants reading its stack.
5. Clean up (stop mock GitHub before `instance clean`; follow
   [Instances](instances.md) cleanup rules):

   ```sh
   ATTN_INSTANCE=perfgate pnpm --dir app run real-app:mock-github stop
   ./attn instance clean perfgate
   cd <clone> && git worktree remove --force ../attn--perf-gates
   ```

Reference runtime on Mac17,3 (2026-12-04): 141 s cold build, 976 s for 5 runs
of each workload.

## Measuring on a copy of production

```sh
scripts/gardenpushperf/copy-production.sh <name> [<source db>]
eval "$(attn instance-env <name>)"
ATTN_PPROF=6060 attn daemon ensure
```

- `copy-production.sh` copies `~/.attn/home.db` read-only and neutralizes
  external links: copied sessions stay offline without monitors (idle numbers
  on a copy therefore exclude monitors), and phone access is off with no phone
  paired.
- `ATTN_PPROF=<port>` serves `/debug/vars` and `/debug/pprof/{heap,allocs,profile}`
  on loopback. Per-session memory lives in the PTY host, not the daemon heap.
- Before repeating a daemon run on a copy, back up and restore the copied DB
  with `sqlite3 <dataDir>/home.db ".backup <file>"`.

## App frames and version memory

- On a named instance (or `ATTN_AUTOMATION=1`), quitting the app after a slow
  frame (>16.7 ms) writes frame stats (`rune-perf`) to
  `<appLocalDataDir>/debug/perf/perf.json` (and the slow frames to `perf.log` /
  `perf-incident-NN.json`). A run without a slow frame writes no file. An idle window
  draws nothing, so frames recorded during a burst equal the burst's frames.
- For memory across versions, query `process_samples` in attn-ingest's
  ClickHouse (or `analytics_outbox` where `stream = 'sample'` in a local DB
  copy) grouped by `build_version, build_commit, role, panes_drawn`.
- **macOS WebKit trap:** an app launched from a terminal (including
  `bridge --launch`) reports no `webkit_*` process entries. To sample browser
  tile WebKit memory on an instance, launch through launchd:
  `launchctl submit -l <label> -- <app executable>`, and `launchctl remove <label>`
  before quitting.
