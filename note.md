# The Rust tests of a landing run side by side

A landing that changes Rust code ran the 131 test programs of `rust/` one after another, although each is its own process and most of them use one core. In real landings of today that step took between 671 and 996 seconds.

```mermaid
flowchart LR
  subgraph before[Before]
    direction LR
    a1[program 1] --> a2[program 2] --> a3[program 3] --> a4[... 131]
  end
  subgraph after[After]
    direction LR
    s[scheduler] --> b1[program 1]
    s --> b2[program 2]
    s --> b3[program 3]
    s --> b4[up to cores / 4]
  end
```

On ai-sandbox, the test programs alone, in turn with each other under the usual load (median):

| | One after another | Side by side |
|---|---|---|
| Seconds | 324 | 107 |
| Runs | 5 | 10 |
| Failed tests | 0 | 0 |

## How it works

`go tool test-history capture cargo --side-by-side` builds the tests, then asks Cargo how it would start each program: Cargo hands a program to the runner that its configuration names, and that runner only notes the folder, the command and the environment. Then one loop starts the programs. A new one starts while fewer than a quarter of the cores' number run and 3 GB of memory are free for each. There is always at least one.

The output of a program appears as one block when it ends, in Cargo's own form. So the receipt lists the same tests as before, and a failed test reads as it did.

## What else changed

- The test that replays Go's values on the store took 48 seconds on one core. It now replays its 17 groups on a thread each and takes 12 to 17.
- A test of `attn-rt` starts copies of itself. What they print no longer counts as tests, which happened now and then before.

The app's tests stay as they were. One program takes most of their time and already uses every core, so running the others beside it gains nothing.
