The list of flaky tests moved from a daily GitHub issue to a page that is always current: https://attn-test-history.int.caketroll.cloud/flaky. It opens on the tailnet without a login.

The page sorts tests that failed on `main` by the rules that landings already use:

| Part | Meaning |
| --- | --- |
| Flaky now | failed and passed on the same commit |
| Failed and did not pass | no pass on that commit, so perhaps a real break |
| Quiet since | flaky once, then passed on 60 commits or more |
| Fixed waits | passes, but only sits out a timer |

It replaces the workflow that rewrote the issue "CI flake ledger", its script, and `go tool test-history report`. The sheriff skill and the app harness guide now name the page.

`measure-scenario-durations.mjs` read the files that the script downloaded. It now asks the history service, in about two seconds, so it runs without a preparing step.

CI's own times are on the same site at [/ci](https://attn-test-history.int.caketroll.cloud/ci): how long each job waited for a runner and how long it ran.
