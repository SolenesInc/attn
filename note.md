`go tool test-history` `land`, `select` and `explain` now ask the history service (SolenesInc/attn-test-history, deployed on Oven) what failed on main and what each test costs. They no longer download every receipt into a mirror and decode it.

On this Mac, at the same main commit, the choices are identical. `land` dropped from 11.9 s and 3.1 GB RSS to 0.7 s and 32 MB. `select` dropped from 13.3 s and 2.9 GB to 0.7 s and 24 MB. `explain` dropped from about 6.5 s to 0.45 s.

When the service does not answer, `land` runs the baseline and the tests the change touches. `sync` only uploads. `report`, `replay` and the scenario-duration measurement read CI's receipt artifacts (`scripts/ci-flake-report.sh`).

Older checkouts still download the mirror: rebase before your next test run.
