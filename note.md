No test launches plain Codex any more, except the two plain subtests that the next landing deletes along with the plain launch path.

- The snooze and seed-wait wire tests run on fake Claude. The first snooze test spawns Claude through the resume picker, so its snooze still lands before the first conversation report.
- The reviewer-dwell tests run on shared Codex in a step-clocked world. To let that world step past the one-minute dwell, the session monitor's reviewer dwell is now a named step-clock timer (`reviewer-dwell`), as folder-trust reads already are. Production still reads real time.
- "A reviewed approval stays working while the terminal reports work" is decided by `sessionstate.Resolve` alone, and `TestClauseOrder` already guards it, so its wire test goes.

Part of plot `remove-old-plain-codex-integration` (s-292b5k), child `tests-stop-launching-plain-codex` (s-257be5).
