# Rust reads and writes markdown exactly as attn does today

attn turns the markdown of docs and seeds into its own document format to edit them, and back into markdown to save or show them. That code is Go, built on a markdown library called goldmark. The daemon is moving to Rust, and a Rust markdown library that reads one list or link differently would quietly change people's pages.

So the Rust version is a conversion of goldmark itself, not a different library. Nothing you see changes yet: the running daemon still uses the Go code, and the Rust daemon will call the new code when its documents are converted.

```mermaid
flowchart LR
  subgraph before[Before]
    A1[Go daemon] --> G1[Go: import, export, document type]
    N1[App] --> T1[App's own copy of the document type]
  end
  subgraph now[Now]
    A2[Go daemon] --> G2[Go: import, export, document type]
    N2[App] -->|document type| C[Shared Rust crate attn-markdown]
    R[Rust daemon, later] -.->|import, export| C
    G2 -->|writes expected results| V[Made-up test cases]
    V -->|checked against| C
  end
```

Two Rust candidates were measured against Go on 5,137 real Notebook documents:

| Candidate | Documents that import differently |
| --- | --- |
| pulldown-cmark, a ready-made Rust library | 9 |
| goldmark converted to Rust | 0 |

The converted version also writes all 5,137 back to the same markdown as Go. Those documents are private and stay out of the repository. What the repository keeps is made up: 1,586 markdown texts and 600 documents, with the results Go gives for them. If goldmark or attn's Go changes a result, the Go test fails until the cases are written again, and then the Rust test fails until the Rust follows.

Two limits remain. Quotes or lists nested thousands of levels deep crash the Rust version, while Go reads them; 1,000 levels work. A very long paragraph of emphasis that never closes imports about seven times slower than in Go, with the same result.
