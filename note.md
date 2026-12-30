The next step towards **attnsync** as attn's own sync of the Notebook: many files edited or deleted at once now reach the other machine sooner. Only attn's tests use attnsync so far. Real Notebooks still sync with the Go program, and nothing changes for anybody who runs attn.

Before, the engine waited for the disk several times for every single file. Now up to 16 files share those waits, and each file is still safe on the disk before the next step:

```mermaid
flowchart LR
  subgraph Before
    a1[file 1: save, move into place, record] --> a2[file 2: save, move into place, record] --> a3[file 3 ...]
  end
  subgraph Now
    b1[save 16 files] --> b2[move 16 into place] --> b3[record 16]
  end
```

Measured with 10,000 made-up files on a quiet Linux machine:

| | Go | Before | Now |
|---|---|---|---|
| 300 edits, three tries | 6.7, 3.0, 2.8 s | 3.2, 5.8, 3.2 s | 1.6, 1.4, 1.5 s |
| 2,000 deletes, without the 20 s that attnsync waits on purpose before many deletes | 8.3 s | 18.2 s | 5.6 s |

On a busy disk, 2,000 deletes are still slower than with Go: 13.2 s against 8.1 s, again without the 20 s.

A home that is about to move also no longer waits for a large file that is still on its way to it. The file goes on afterwards, from the part that had arrived.

The change here is only the version of the engine that attn builds with.
