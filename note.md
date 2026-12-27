# The gate chooses its script tests in seconds

Before its tests, the gate looks which script tests name a changed file. It started a new search for every file, every script test and every parent folder.

```mermaid
flowchart LR
  f[changed files] --> p[one pass per script test] --> t[tests to run]
```

| Landing | Before | Now |
|---|---|---|
| 1,377 files, "Delete the Go daemon" | 534 s | 9.5 s |
| 4 files | 8.9 s | 3.7 s |

The choice is the same for both. The step now has a name in the gate's times: `choose-script-tests`.

This landing also repairs `in-gate-clone_test.sh`, which failed on `main` about once in six runs, because it read a pipe that was just closing.

## The gate's build folders really stay now

An earlier landing meant to keep the clones' build folders away from mbx's clean-up. mbx moved them back with the next build. It now builds in the clones without that feature.

| | Before | Now |
|---|---|---|
| Size limit of a clone's folder | 32 GB, passed within a day | 64 GB |
| Over the limit | everything goes, 6 to 8 minutes to build again | first only compiler state unused for a day |
