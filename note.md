Tests on `main` kept failing now and then with "text file busy", and each repair fixed only the test that had failed. Now a lint refuses the mistake before it lands.

The failure is a race between two tests. One test writes a small program, such as a fake `codex`, and starts it. While the file is open for writing, another test in the same process starts something else, and that new process inherits the open file for a moment. Linux refuses to run a file that anybody has open for writing.

```mermaid
sequenceDiagram
    participant A as Test A
    participant F as fake codex (a file)
    participant B as Process that test B starts
    A->>F: opens it and writes
    A->>B: test B forks, and B inherits the open file
    A->>F: closes it
    A->>F: runs it
    F-->>A: text file busy, since B still holds it
    B->>B: starts its own program and lets go
```

There is now one way to write such a program in each language. In Rust it is `write_program`, in a small crate that only tests use: another process writes the file, so the test never has it open. In Go it is `WriteExecutable`, which was already there and keeps other starts waiting while the file is open. All the tests that wrote programs by hand have moved to one of the two.

Two existing lints refuse the old way and name the function to use. `make lint-harness` reads the Rust code:

```text
rust/attn-adapters/src/codex/tests.rs:207: makes path, which it wrote, a program
Write it with attn_test_programs::write_program.
```

`make lint-go` does the same for Go tests. Both fail on the code from before the last repair. On a 24-core machine they add 0.6 s and 0.1 s to a landing. One Rust test that plants about 3,300 files, `every_step_leaves_what_gos_leaves`, takes 7.5 s instead of 4.0 s when a landing runs it.

The lints read the shape of the code, so they miss a mode set on the open file, a program that a test copies into place, or one that a Go helper writes and its caller makes executable through a variable.
