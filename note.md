# The Rust daemon can build attn's prompts and read what agents wrote

The Go daemon still does all the work, and nothing calls this code yet. The Rust daemon that is being built (plan `s-ybcemz`) now has seven more of its parts, in one crate, `rust/attn-transcript`: `prompts`, `sessioncost`, `transcript`, `activity`, `classifier`, `hooks` and `attnskill`.

**A prompt is still edited in one place.** Go and Rust read the same content files and the same generated catalog.

```mermaid
flowchart LR
  content[prompt content files] --> go[Go daemon]
  content --> rust[Rust crate]
  defs[prompt definitions, in Go] --> catalog[generated catalog]
  catalog --> rust
  go -- prints expected values --> values[recorded answers]
  values --> test[Rust tests compare every answer]
  rust --> test
```

**How we know that both agree.** Go prints the answers: every rendered prompt, the reading of recorded and damaged transcripts, costs, and what a home folder looks like after skills are installed or removed. The Rust tests compare each one. When you change one of these Go packages, the check that the values are current fails until you print them again, and the Rust tests then show what to port.

**What differs on purpose** is listed in `rust/attn-transcript/LEFT_OUT.md`. The largest item: the prompt definitions stay in Go until Go is removed.

The shared crate `attn-rt` gained a folder walk, indented JSON and the removal of an empty folder, each as Go does it.
