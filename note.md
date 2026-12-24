The new Rust version of attn's background program got safer around starting and stopping other programs. It is still in no app and no release, so nothing you use changes.

A reviewer on another vendor's model read the Rust that keeps terminals and agents running. This fixes what it found:

- Giving up on opening a terminal at the wrong moment could end the whole background program. It now only cleans up.
- A request to an agent's host that was already too late was still sent. It no longer is.
- A terminal host that was given up while it started could stay behind. It is now asked to end, and no other program can be hit by mistake.
- On a Mac, a program started at an unlucky moment could keep one of attn's connections open for as long as it ran.
- On a Mac, replacing attn's file while it ran would have stopped it from starting anything.

```mermaid
flowchart LR
  A[attn's background program] -->|"its file is unchanged"| B[launcher: closes what is not for the program] --> P[the program]
  A -->|"its file was replaced"| D[direct start: closes the same, a little slower] --> P
```

Two tests of terminals now also run on a Mac. The Go program that you use today does not change.

This has not run on a Mac yet, because GitHub had none free. A run of the landed version follows.
