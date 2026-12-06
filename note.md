Removes 26% of attn's tests (2,148 of 8,206) so CI and local verification run faster. An audit of the whole suite chose two kinds of change. It deleted tests that keep no promise another test doesn't already keep: duplicates, variants of a kept case, tests a wire or stack test subsumes, and tests of internals. It merged near-duplicate pairs, folding the one check a test added into the test with the same setup, so one test keeps both promises. Each deletion was confirmed by an independent skeptic that named the covering test. A second pass rechecked every deletion against the suite left after all of them, and brought back 358 tests and 3 scenarios whose promise nothing left would guard.

| Suite | Before | After |
|---|---|---|
| Go | 3,991 | 3,078 |
| Rust | 3,796 | 2,680 |
| JS | 317 | 241 |
| Shell test files | 27 | 23 |
| Packaged-app scenarios | 75 | 36 |

Of the audit's 549 merges, 507 landed. 8 were skipped because the plan didn't fit the code, 9 were reverted because the merged test failed, 21 were reverted because review found the survivor had lost one of the checks, and 4 gave way to main, which had deleted or rewritten one of their tests while this work was under way. Every merged and restored test passed on its own run.

The last commit fixes a test that failed on main every run: `TestEveryCommandRefusesAnArgumentItDoesNotTakeSayingWhichItDoes` returned 72,622 characters from its script, past what attn keeps of a script's answer, so the JSON it read was cut. It now returns the 37,880 characters it checks.

Receipts: on linux/amd64, the deleted Go tests accounted for 7.8 of the 52.8 summed median minutes, measured on the main this work started from. The absorbed Go tests ran another 6.5 minutes on their own; their checks still run inside their survivors, but their setups are gone. The scenario shard weight drops from 997 s to 528 s. Each deleted test, with its reason and covering test, is in `applied-deletions.json` on seed s-vetcxh, and each merge's outcome is in `merges.json` there.
