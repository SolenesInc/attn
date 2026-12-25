A landing that renames a Go test can no longer stop the Rust daemon's checks on `main` unnoticed.

attn's daemon is moving from Go to Rust. To judge the Rust one, CI runs a list of the Go tests against it, by name. The shelf landing (7f44a42) renamed one of those tests and left the old name in the list, so that CI job stopped before it ran a single test.

The list has the new name now, so the job runs its tests again.

Only CI compared the list with the tests, after a change was already on `main`. The landing gate now does it before the push, whenever a landing changes a Go test or the list. It takes less than a second:

```text
scripts/rust-target-tests names tests that do not exist:
./internal/daemon TestModulesRunAShownProgramForTheSidebarAndForAnyAppButNotForATitleBar
```
