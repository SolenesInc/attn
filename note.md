The Go tests of the daemon should finish about two minutes sooner in CI. No test changes.

A `Daemon (n)` job took 80 to 110 seconds inside its test step before the first test started. Two things caused that:

- Every shard starts the program that records test results. It was not built yet, so six shards compiled it at the same moment, on four cores.
- The two test packages were compiled one after the other, and each shard repeated `go vet`.

| Four cores, Go cache of a day before | before | after |
|---|---|---|
| start of the script to the first test | 75 and 80 s | 38 and 40 s |

The recorder is now built once, the two packages compile together, and `go vet` runs once per package. I put a faulty `Printf` in a test, and the job still failed.

The shards are also spread over five machines instead of four. With five or six shards on four cores they slowed each other down, to between 172 and 422 seconds each. The real gain of this part shows in the next full run.
