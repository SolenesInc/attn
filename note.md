# The landing gate no longer runs tests because they failed under the race detector

Before a change lands on `main`, attn's gate runs a short list of tests. Part of that list is chosen from history: a test that failed on `main` stays in every landing until it has passed on 30 later commits.

Go can also run tests with its race detector (`-race`), which is slower and finds different faults. The gate never uses it. But the history kept those failures too, and a failure found with `-race` could only be cleared by 30 more passes with `-race`. Hardly any run does that, so such a test stayed in every landing for weeks. The gate ran it without `-race`, where a race seldom shows.

```mermaid
flowchart LR
  A["An agent repeats a test<br/>with -race on a main commit"] --> B["The failure goes<br/>into the history"]
  B -- before --> C["Every landing runs the test,<br/>without -race, for weeks"]
  B -- now --> D["explain lists it.<br/>It chooses no landing test"]
```

For a change to the daemon's Rust and Go code, measured on 26 December:

| Tests the gate chooses | Before | After |
| --- | --- | --- |
| Always run for such a change | 26 | 26 |
| Added because of a failure in the history | 43 | 8 |

**What still protects you.** A test that failed on `main` without `-race` still runs until it clears. Tests that the change touches still run.

**What it gives up.** Nothing in the gate reports a race. That was already so. Most of these failures come from agents who repeat a test by hand, because CI runs only a few tests with `-race`.

`go tool test-history explain --test '<unit>'` now shows a race failure with the line "landings run without the race detector, so this failure does not choose the test".
