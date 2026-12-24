# The tests of installs on other machines no longer depend on which shell runs them

main's CI was red on Ubuntu after the links between machines landed in Rust. This repairs it. Nothing in attn itself changes.

The tests compare what Go and Rust report when attn is installed on another machine. Two of them try a machine where attn is missing, and there the message came from the machine's own shell:

```text
Fedora:  sh: line 1: …/attn: No such file or directory
Ubuntu:  sh: 1: exec: …/attn: not found
```

The recorded answer held Fedora's words, so Ubuntu's failed. The pretended machine in these tests now reports a missing program in one fixed way under every shell. attn's own messages still reach the test unchanged.

## A command that is cancelled while it starts now ends with its children

The first landing of this repair met a rare failure in another test, and the test was right. When the Rust code starts a shell and is cancelled before it has heard that the shell runs, it killed the shell alone. The shell's own children went on:

```mermaid
sequenceDiagram
  participant A as attn
  participant S as shell
  participant C as its child
  A->>S: start
  S->>C: start
  Note over A: cancelled, before it<br/>heard that the shell runs
  A--xS: kill
  Note over C: before: ran on<br/>now: killed with the shell
```

Only the Rust daemon has this code, and it is in no release.
