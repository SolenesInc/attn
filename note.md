# A home move that is interrupted and undone gives the machine its own files back whole

Moving attn's home to another machine keeps what the machine had before, so that the move can be undone. Two of those kept things could be lost when the move was interrupted at a bad moment. Both now survive.

**The enrollment file and the notebook sync state.** The move copies both into a folder for later. If the disk filled up, or attn died, while a copy was being written, the next start took the half-written copy for a finished one. Undoing the move then put that half back, and the machine could no longer read its own enrollment. The copy is now written under a temporary name and renamed when it is whole.

**The local copy of the home's data.** The old home gets a fresh local copy, a mirror, from the move. Undoing the move puts that one aside and brings the machine's own mirror back. If attn died just after that, the next start saw a mirror in place, took it for the move's, and put the machine's own one aside too. It now recognizes that this step is done.

```mermaid
flowchart LR
  A[Undo the move] --> B[Put the move's mirror aside]
  B --> C[Bring the machine's own mirror back]
  C --> D{attn dies here}
  D -->|before| E[Next start puts the own mirror aside]
  D -->|now| F[Next start leaves it in place]
```

Who could have met this: only someone who moved their home to another machine, had the disk fill up or attn die during the move or its undoing, and whose move was then undone. A home move that ran through, and one that was only interrupted once and then finished, were never affected.

No file changes its format or its name, so an older attn can still continue a move that this one started. A copy that an older attn already left half-written stays that way, because nothing marks it as incomplete.
