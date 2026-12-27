# Checks that take too long now say so the same day

On 24 December one step of the landing gate took 31 seconds. Two days later it took 1,072, and nothing had said so. A slow check does not fail, so nobody looked.

Now each check has a limit in minutes, in one file:

| Check | Limit | Today |
| --- | --- | --- |
| The gate before a landing | 5 min | 9 to 15 min for a change to the daemon |
| Every full suite: Linux, Mac, and the tests of our Rune fork | 20 min | Linux 20 to 32 min, the nightly one over 2 hours |

```mermaid
flowchart LR
  G["Gate over 5 min"] --> A["The landing names its<br/>three longest steps"]
  S["A full suite over 20 min"] --> B["The Sheriff's scan names the run<br/>and its longest job"] --> C["A seed holds the repair"]
```

**It never fails anything.** A slow landing still lands, and a slow run is still green.

**It will speak up right away,** because most checks are over their limit today. The scan names only the first slow run of the day on each track, so it does not start an agent for every run. The time counts from the start of a run's first job to the end of its last, so waiting for the run before it does not count.
