# Performance testing

Wall-clock timing cannot gate a landing on a loaded machine. The only landing
gate is `TestEveryCommandStartsWithoutPayingForInitItNeverUses`
(`cmd/attnd/cli_start_stack_test.go`), which caps `GODEBUG=inittrace=1 attn version`
allocations at `maxPackageInitAllocs` (baseline ~4,346 macOS arm64 on
2026-12-08, ~4,256 Linux on 2026-12-08; `make lint-go` also bans heavy init
dependencies by name and package-level `regexp.MustCompile` in the attn
packages `attn` links). Raise
the limit only when you can name what the extra init work buys, and record the
measurement on the constant. For other performance checks, see the
`verify-perf` skill.

## Tool index

Pass `--help` to any script for flags and output fields.

| Surface | Command | Notes |
| --- | --- | --- |
| Go microbenchmarks | `go test -run '^$' -bench . -benchmem ./internal/daemon/ ./internal/transcript/` | Compare `allocs/op`; compare `ns/op` only on the same machine. |
| App gates (macOS) | `ATTN_HARNESS_INSTANCE=<name> node app/scripts/real-app-harness/scenario-perf-gates.mjs` | Uses `proc_pid_rusage`; compare retired instructions when CPU core placement differs. Real Mac only; from another machine, see [Run the app gates on the MacBook](#run-the-app-gates-on-the-macbook-from-another-machine). |
| Terminal streaming | `ATTN_HARNESS_INSTANCE=<name> pnpm --dir app run real-app:scenario-perf-pty-stream -- --workload drawn\|hidden\|unmounted` | Add `--profile-dir` / `--pprof-port` for profiles (not for baselines). |
| Real-app memory | `pnpm --dir app run real-app:scenario-perf-{baseline,cold-warm,leak-soak}` | `cold-warm` and `leak-soak` wipe their instance; use `INSTANCE=perf`. Pass `--record-baseline` only for intentional footprint changes. |
| Garden push / read | `go run ./scripts/gardenpushperf` / `go run ./scripts/gardenreadperf` | Run in a production-copy instance's env with `-vars http://127.0.0.1:<port>/debug/vars`. |
| Session facts | `go run ./scripts/sessionfactperf -vars http://127.0.0.1:<port>/debug/vars -n 10` | For before/after, profile `/debug/pprof/profile` and `/debug/pprof/allocs` (`projectSessionStateChanged`); worktree sweeps add idle noise. |
| Shared PTY host | `bash scripts/measure-pty-host.sh <host-bin> <name>` | See `pty-host/AGENTS.md`. |
| App over a real link to a remote home | `node app/scripts/real-app-harness/remote-home-traffic.mjs` | Bytes from `scripts/wirecount` as the daemon's ssh ProxyCommand; connect, idle, reconnect, echo under flood, Cmd+P, upload. |
| Scripted tiles | `cargo run --release -p attn-tile --example measure -- [frames\|hostile\|twenty\|desktop\|ops\|hidden]` | Windowless runtime; "update" is the drawing thread's CPU for one frame, before GPU work. `desktop` splits it into scripts, renders and Rune, with commits a frame, for animated tiles beside idle ones. The receipts on `native/crates/attn-tile/src/fences.rs` come from it. |
| Land / CI cost | `scripts/measure-verification-cost.py [--runs 1 land]` | Uses `/tmp/attn-verification-cost.lock`; runs in an isolated scratch clone. |

## Run the app gates on the MacBook from another machine

The app gates measure only on a real Mac, because the macOS VM's numbers are
not representative ([macOS VM](macos-vm.md)). An agent on oma or another
machine runs them on the user's MacBook through an attn terminal, and nobody
at the Mac needs to do anything. The gates keep the harness's parked launch
([real-app harness](../../app/scripts/real-app-harness/AGENTS.md)), so the app
never takes focus.

1. Open a shell in the Mac's attn clone with
   `attn terminal open --host <mac> --cwd <clone>`. [macOS VM](macos-vm.md)
   says what `<mac>` is. If the Mac is asleep or unreachable, wait for it. Do
   not wake it.
2. Build the commit to measure on an instance of its own, then run the gates.
   Use the `release` profile: a named instance builds with `fast` by default,
   which compiles `attn-app` at `opt-level = 0` and so measures a build that
   never ships. `caffeinate -i` keeps the Mac from idle sleep until the
   command ends. Type each command with `attn terminal run`, and wait for it
   with `attn terminal wait <terminal> --until prompt`.

   ```sh
   git fetch origin main && git worktree add --detach ../attn--perf-gates <commit>
   cd ../attn--perf-gates && pnpm --dir app install --frozen-lockfile
   caffeinate -i env ATTN_APP_CARGO_PROFILE=release make install INSTANCE=perfgate
   caffeinate -i env ATTN_HARNESS_INSTANCE=perfgate node app/scripts/real-app-harness/scenario-perf-gates.mjs \
     --workloads idle1,quiet4,rest,stream,launch
   ```

3. Read one `{"type":"summary"}` line per workload. The artifacts folder
   that the `ATTN_VERDICT` line names holds `runs.jsonl` and each rest
   sample.
4. Read `rest`'s signs. `metalHeapPurge` counts a timer whose every sample is
   Apple's Metal driver releasing its heap after launch
   (`AGX::Device::purgeDevice`, then `AGX::Heap::shrink`), so that driver work
   never counts as `timer`. It showed in 1 of 5 samples on 2026-12-04. Any
   other timer still counts as `timer`. Read its stack in the sample to find
   what woke the app.
5. Clean up. The gates leave the instance's mock GitHub running, so stop it
   first. Then clean the instance, remove the worktree, and close the terminal
   with `attn terminal close <terminal>`. If `instance clean` cannot stop a
   process, leave it and report the output
   ([drive-attn Cleanup](../../.agents/skills/drive-attn/SKILL.md#cleanup)).

   ```sh
   ATTN_INSTANCE=perfgate pnpm --dir app run real-app:mock-github stop
   ./attn instance clean perfgate
   cd <clone> && git worktree remove --force ../attn--perf-gates
   ```

On the MacBook (Mac17,3) on 2026-12-04, the build took 141 s from an empty
target folder, and the gates took 976 s (5 runs of each workload).

## Measuring on a copy of production

```sh
scripts/gardenpushperf/copy-production.sh <name> [<source db>]
eval "$(attn instance-env <name>)"
ATTN_PPROF=6060 attn daemon ensure
```

- `copy-production.sh` copies `~/.attn/attn.db` read-only and neutralizes
  notebooks, crew homes, outposts and automations. Copied sessions move to a
  non-existent `copy source` outpost so they stay offline without monitors
  (a copy's idle numbers therefore exclude monitors).
- `ATTN_PPROF=<port>` serves `/debug/vars` (`ws_addr`, `worker_pids`,
  `doc_subscriptions`) and `/debug/pprof/{heap,allocs,profile}` on loopback.
  Per-session memory lives in the PTY host, not the daemon heap.
- Before repeating a daemon run on a copy, back up and restore the copied DB
  with `sqlite3 <dataDir>/attn.db ".backup <file>"`.

## App frames and version memory

- On a named instance (or `ATTN_AUTOMATION=1`), quitting the app writes frame
  stats (`rune-perf`) to `<appLocalDataDir>/debug/perf/perf.json` (and slow
  frames >16.7 ms to `perf.log` / `perf-incident-NN.json`). An idle window
  draws nothing, so frames recorded during a burst equal the burst's frames.
- For memory across versions, query `process_samples` in attn-ingest's
  ClickHouse (or `analytics_outbox` where `stream = 'sample'` in a local DB
  copy) grouped by `build_version, build_commit, role, panes_drawn`.
- **macOS WebKit trap:** an app launched from a terminal (including
  `bridge --launch`) reports no `webkit_*` process entries. To sample browser
  tile WebKit memory on an instance, launch through launchd:
  `launchctl submit -l <label> -- <app executable>`, and `launchctl remove <label>`
  before quitting.
