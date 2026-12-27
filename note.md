# App scenarios run on main, not before every landing that could need them

A scenario starts the whole app on Linux and drives it like a person would. Until now a landing ran some of them first: those that a changed feature description lists, and those that had failed on `main` lately.

That was the slowest thing a landing could do. 6 of 34 landings since the evening of 26 December picked some, and waited 18 minutes in the median for them, up to 26. Meanwhile no scenario has stopped a landing since 14 December, in 25 finished runs on GitHub. And `main` runs every Linux scenario again right after the landing.

```mermaid
flowchart LR
  C["A landing"] --> Q{"Does it add or change<br/>a scenario?"}
  Q -- "yes" --> R["Run that scenario<br/>on Linux first"] --> M["main"]
  Q -- "no" --> M
  M --> A["All Linux scenarios"]
```

**What we give up:** a change that breaks a scenario now shows on `main` after the landing and gets repaired there.

**What stays:** a new or changed scenario still has to pass on Linux before it lands, because its author may have run it only on a Mac. `go tool test-history explain` still shows when a scenario failed, and now says why no landing runs it.
