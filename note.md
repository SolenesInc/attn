# A landing runs only what it can break, and agents can no longer start a full list

Before a change reaches `main`, `land` runs checks on it: the gate. Since 24 December agents spent hours in full test lists, in the gate and by hand. This landing removes the last places where the gate ran more than the change can break, and makes the full lists refuse an agent.

```mermaid
flowchart LR
  A["A change"] --> C["The compiler reads all of the app<br/>or the daemon, and all of its tests"]
  C --> T["Tests of the changed crates only"]
  T --> M["main"]
  M --> F["Every list, after each landing"]
  X["An agent types make test"] --> R["Refused, with the command<br/>for one named test"]
```

| What a landing changes | Ran before it reached `main` | Runs now |
| --- | --- | --- |
| Only the app | every app test, and the daemon tests that failed on `main` lately, for which it first compiled a daemon it had not changed | the tests of the app crates it changed |
| The daemon's workspace file `rust/Cargo.toml` | the tests of all daemon crates | none, unless it replaces a dependency |
| A script that no script test names | every script test | none |

**An example.** A fix in `attn-tile`, the crate that draws tiles, now runs the tests of `attn-tile`. The 2,324 window tests of `attn-app` run on `main` after the landing. Of the 152 landings since 24 December that touched the app or a file it reads, 6 would have run every app crate, because they replaced a dependency, and 99 would have run `attn-app`.

**What this gives up.** A change in shared code such as `attn-ui` that compiles but breaks a window is found on `main`, a few minutes after it lands, and repaired there.

**Who can still start a full list.** A person in their own terminal, CI, and the script that moves the Rune version, because any app test may notice that move. In an agent's session `make test`, `make test-native`, `make test-scripts` without names, a bare `scripts/test-go.sh` and `scripts/rust-target-tests.sh` print what to run instead. `AGENTS.md` states the rule and its reason.
