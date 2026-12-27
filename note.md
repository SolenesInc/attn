A landing no longer runs a Rust crate's tests only because one of them failed on `main` lately.

Until now such a test ran in every landing until it had passed on `main` 30 times, whatever the landing changed. The landing had to compile that crate and its tests first. One landing that changed a daemon test and its stand-in agent took 128 s, and 56 of them went to three crates it had not touched.

```mermaid
flowchart LR
  F[A test failed on main and passes there again] --> G{Which kind?}
  G -- Go test of the daemon --> N[The next landings run it until it has passed 30 times]
  G -- test of a Rust crate --> C{Does the landing change that crate?}
  C -- yes --> A[It runs with all tests of that crate]
  C -- no --> M[main runs it after the landing]
```

| The last 50 landings before this change | Before | After |
| --- | ---: | ---: |
| Median | 201 s | 193 s |
| All together | 177 min | 165 min |

"Before" is measured. "After" is computed: the steps of these tests are taken out of each recorded landing.

Since 23 December these tests ran 227 times in 111 landing runs and stopped none. What is given up: when such a test breaks again through a change in another crate, `main` shows it after the landing instead of before.

`go tool test-history explain --test 'cargo <crate> --test <name>'` now says that `main` runs the test and when a landing does.
