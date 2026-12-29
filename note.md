# A test of stopped runs no longer hangs on small machines

attn's gates run a Rust project's test programs beside each other, as many as
the machine has room for. One of our own tests checks what happens when such a
run is stopped: a program that had already failed must stay reported as failed,
and the program that the stop cut short must be reported as interrupted.

That test hung in CI for 20 minutes. It kept one program running on purpose and
waited for another to fail. A CI machine has four cores, which is room for one
program at a time, and programs start in the order their builds finish. When the
waiting program was built first, the failing one never started:

```mermaid
flowchart LR
  subgraph before["Before, one program at a time"]
    A["slow runs until it is stopped"] -.->|never reached| B["crash fails"]
    B -.-> C["test sends the stop"]
  end
  subgraph after["Now, at any number at once"]
    D["doc test fails"] --> E["library tests run until stopped"] --> F["test sends the stop"]
  end
```

The fault was in the test. Running programs one after another is right on a
small machine, and `cargo test` would wait for the same program too. The test
now takes its failure from a doc test, because doc tests always start first. It
is also stricter: it used to accept that the interrupted program was missing
from the report, and now it does not.

The gates and what they print are unchanged.
