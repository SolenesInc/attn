# The Rust daemon stands on one shared base of attn's small rules

Nothing changes in the attn you run. The daemon there is still the Go one, and the Rust daemon is in no app or release.

attn's daemon is being rewritten from Go to Rust, one package at a time. Almost every package leans on the same small ones: where attn keeps its files, which settings exist, how a command is refused, how ids and list positions are made, how the log is written. Those 25 packages now have a Rust copy in one place, `rust/attn-foundation`. The people and agents who convert the rest can start from it.

```mermaid
flowchart TD
  subgraph before[Before]
    D1[Rust daemon] --> C1[its own partial copies:<br/>paths, log, build facts, launch environment]
  end
  subgraph after[After]
    D2[Rust daemon] --> F[attn-foundation<br/>25 small packages]
    N[packages converted next:<br/>Git, garden, harnesses] -.-> F
    F --> R[attn-rt<br/>files, clock, Go's text and path rules]
    F --> P[generated wire types]
  end
```

## How the two stay equal

The Go code prints what it answers, and the Rust tests compare. For example, Go writes down where the data, the socket and the port end up for many mixes of environment and `config.json`, and the Rust answers the same list. The table of settings and the list of commands are not copied by hand. `make generate-types` writes them for Rust from the Go source, as it does for the CLI, and CI fails when they are out of date.

A second reader went through each Rust file beside its Go. What they found is fixed. For example, Go accepts a key in `config.json` in any letter case and lets the last one win, and Rust now does too.

## What works differently from Go

- **The log has a thread of its own.** In Go, each line takes a lock and waits for the disk. In Rust, a line is handed to the thread, so a slow disk holds up no other work. A stop waits until the last line is written.
- **A start without `HOME` is refused.** The Rust daemon runs only a part of attn, so it must never open a real attn folder. Without `HOME` it cannot tell which folders those are, so it says so and stops.

Each part that was left out is listed with its reason in `rust/attn-foundation/LEFT_OUT.md`. The keychain and the last parts of the test clock follow in the next landing.

The landing also repairs two things around the build: the commit hook no longer reformats these generated files, and the build store knows that the Rust daemon's build reads the color schemes.
