Agent docs in this repository now hold rules and facts, not the history behind them.

Agents had been writing who ordered a rule, on which day, and what one probe measured, right beside the rule. An agent that reads "the run took 10 to 27 minutes" takes that as normal, although those runs had a problem. This landing removes such text from `AGENTS.md`, the skills and `docs/internal`. Facts about other programs keep the version they were seen on, because that says when to check them again. The removed measurements are in a note on seed `s-f2qgwt`.

A check keeps it that way. `scripts/check-agent-docs`, which runs in the landing gate and in CI, now refuses a calendar date or "the user decided this" in that prose:

```text
AGENTS.md:39: 'The user ordered this' is history; state the rule or fact as it is now, ...
```

Dates in code font and in links pass, and so does `rune-syncs.md`, which is a dated log. The check cannot see a number with no date that came from one bad run, so the docs review now asks about those.

`AGENTS.md` itself is shorter. The user removed its rules on killing processes, naming a requirement before adding machinery, locks, and receipts in comments, and added one: measure and optimize animations.
