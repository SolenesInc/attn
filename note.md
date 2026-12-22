# Tests of a Claude agent wait until its mod is polling again

Test-only behavior; production runs without a step clock, where every hold is a nil check.

A Wire test that settles the daemon as a program now also waits while the fake Claude mod is away from its poll: before its first poll, and after the daemon gave it something until it asks again. The daemon sends one receipt when a mod's poll waits and one when it ends, and the fake terminals hold the test's clock between them.

```
mod polls ──▶ daemon: "waiting"  ──▶ clock free
daemon gives it a prompt: "away" ──▶ clock held ──▶ mod takes it, polls ──▶ "waiting"
```

`TestARingToAClaudeWhoseModHasNotPolled…` failed 14 of 25 runs as a program before this, passes 40 of 40 with it, and now runs that way.

The daemon also holds the clock while it reports to its own home, and lets go while such a report waits for an agent's doorbell or on an outpost.
