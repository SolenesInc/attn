# Queue 24 daemon shards across 4 workers in `scripts/test-go.sh`

First 8-job push run (`52763282404`, `5e3be63b67`) took 20.3 min wall clock because `daemon-7` ran alone for the last 160 s of `Daemon (3)` on an AMD EPYC runner while `Daemon (2)` and `(4)` received Intel 6975P runners at twice the speed.

- `scripts/test-go.sh`: replace immediate unbounded fan-out with a bash 3.2-compatible fixed worker pool (`ATTN_GO_TEST_MAX_JOBS`, default `4`) using atomic `mkdir` claims. Queues `packages` and `attn-*` ahead of `daemon-*`, captures each job's exit status and log, prints passing logs to stdout, and prints failing logs + `Go test job failed: <name>` to stderr while failing the run.
- `.github/workflows/ci.yml`: return `ATTN_GO_TEST_SHARDS` to `24` with an updated receipt comment and balance shards across the 4 `Daemon` jobs (`(1)` 6 daemon + `packages` + 2 `attn`, `(2)` 7 daemon + 1 `attn` + `attnsync`, `(3)` 8 daemon + 2 `attn`, `(4)` 3 daemon + 1 `attn` + `drivers` + `testworld`).
- `scripts/test-go_test.sh`: deterministic FIFO-driven proof (no sleeps) running 6 jobs at `ATTN_GO_TEST_MAX_JOBS=2` in both failing (`daemon-2` exits 1) and passing cases plus `ATTN_GO_TEST_MAX_JOBS` validation. Verified 10/10 runs, `actionlint`, and `scripts/refuse-full-list_test.sh`.
