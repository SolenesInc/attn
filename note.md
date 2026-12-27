After a change to attn's wire protocol lands, the next landings on the same Linux machine compile much less. The gate, the checks that `land` runs before it pushes, builds attnd and the Rust tests in folders that the machine keeps. Those folders now take crates that the machine has already compiled from mbx, its shared build cache.

```mermaid
flowchart LR
  M[main's background build] --> S[(mbx's store)]
  W[agents' worktrees] <--> S
  S -->|new| T[gate: attnd and Rust tests]
  C[gate: clippy and the app] -.->|still on their own| C
```

Times on ai-sandbox, 27 December 2026, in a replay of one wire change:

| Build | Before | After |
| --- | ---: | ---: |
| attnd | 85 s | 9 and 23 s |
| Tests of attn-chats | 41 s | 16 s |
| attnd after a small edit | 6.5 s | 7 s |

A landing that changes the wire itself gains nothing, because nobody has compiled its crates yet. No real gate had run with this before it landed.

Sharing was off because mbx had put old or foreign code into builds. Those faults are repaired in our fork. To check, one kept folder went back and forth between four versions in nine builds. Its attnd and test programs were byte for byte those built from nothing, and the comparison noticed an old crate, prompt or migration put in on purpose. It also held after mbx's copies of generated files were deleted.

The build store still refuses a program that read files outside its checkout. It makes one exception: mbx's copy of a generated file, when the same build generated the same bytes.

Clippy and the app's folders stay as they were, because they gained 5 to 10 seconds at most. So does the Mac, where none of this was tried. The first gate in each folder starts with an empty `rust/target` once.
