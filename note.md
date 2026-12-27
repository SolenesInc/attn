# The gate runs the tests that hold a copy of what a landing changes

On 27 December, `main` was red for almost three hours, although each landing had passed its gate. The gate is the short check that `land` runs before it pushes. It builds everything a landing touches, but runs only the tests that it thinks the landing can break. In five landings, it left out the test that broke.

Most of those tests had one thing in common: they hold a copy of something that lives elsewhere. One landing changed a sentence that every agent reads when it starts. A test in another part of the code compares a whole launch, with that sentence in it, to a recording. The landing did not touch that part, so the gate did not run the test.

The gate now knows where the copies are. The diagram shows which tests each change adds:

```mermaid
flowchart LR
  P[Text that agents read] --> R1[Recorded launches, inbox texts, session states]
  P --> R2[Recorded answers of asks and of attn guide]
  G[A page of the guide] --> R2
  C[The list of attn's commands] --> R3[Every command that prints JSON]
  M[How modules run] --> R4[All 40 module tests]
```

Two copies are gone. A test that quoted the sentence now reads the file it comes from. A test that listed attn's secret settings by hand now asks the settings themselves.

Two more gaps are closed:

- Some module tests need a helper program that checks a module's scripts. The gate builds it for all tests at once, but `main` builds it only for tests whose names start with `TestModules`. A test with another name passed in the gate and failed on `main`. Now it does not get the helper in the gate either, and its failure says how to name it.
- While one landing was in its gate, another landed that made a check stricter. The first landing broke that check. `land` now runs this check again when it changed during the gate.

## What it costs

The module tests are the only large addition: 24 seconds, one after another. To pay for them, the gate now spreads the daemon's Go tests over five processes. It already did that for another group of tests. These runs were made one after another on the same busy machine:

| Tests | One process | Five processes |
|---|---|---|
| Module tests | 79 and 108 s | 36 and 40 s |
| The Go tests of most landings | 36 s | not measured alone |
| Both | 99 s | 34 s |

Replayed over the last 50 landings, the new choice adds tests to 13. The median gate stays at 234 seconds, and no landing newly passes five minutes. This is an estimate from the recorded steps of each gate, not 50 new runs.

The choice is still a list kept by hand. When a new test records one of these texts, someone must add it to the list. The gate could find such tests itself by comparing the texts with the recordings, but that would also pick recordings that only share a phrase with a text, and one group of those takes 66 seconds to run.

One kind of copy stays open. Some of the daemon's Go tests quote part of a sentence that agents read, and the gate does not run them when that sentence changes. In the last 1,053 landings, this broke `main` once, through the test that now reads the file.
