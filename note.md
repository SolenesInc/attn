The app now takes its live-document diff and transform from one Rust crate, `rust/attn-livedoc`, and that crate gives the same answers as the daemon's Go. A shared file of cases, with every expected value printed by Go, is checked on both sides. The daemon still runs its own Go copy and calls none of the Rust.

Before, the app carried a second copy of both functions with nothing comparing it to Go. Comparing them showed two differences.

One you can see. The app splits text into words the way Go does now, so accent marks, Indic and Thai vowel signs, and characters such as `½` count as words of their own, and a change marks less text:

```text
"add 1½ cups" -> "add 1¾ cups"    before: replaces "1½"     now: replaces "½"
```

The other is kept on purpose. The daemon joins nearby changes into one when it records an edit; the app does not when it replays offline edits or previews a suggestion. Joining there lets an offline deletion between two rewritten words land in the wrong place. The crate offers both: `diff` answers as the daemon, `word_changes` leaves changes apart.

```mermaid
flowchart LR
  GO[Go livedoc] -->|prints expected values| C[shared cases]
  C --> GO
  C --> R[rust/attn-livedoc]
  R --> A[app]
  R -.later.-> D[Rust daemon]
```
