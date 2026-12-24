# Documents, the Notebook and files in Rust

Nothing changes for a person who uses attn. The Go daemon still does all of this work. This landing adds the Rust that will do it once the daemon itself is converted: reading and editing documents, live documents, questions, the titles that bots get, the Notebook's notes and its folder watch, and the service that opens files and keeps copies of them.

One part is in use now. The app had its own copy of the document parser, the writer and the code that merges two people's edits. It now shares them with the new crate, so the app and the daemon cannot come to disagree about a document.

```mermaid
flowchart LR
  subgraph before
    A1[App] --> P1[its own parser, writer and merge]
    G1[Go daemon] --> P2[Go parser, writer and merge]
  end
  subgraph now
    A2[App] --> M[attn-markdown and attn-livedoc]
    D[attn-documents] --> M
    G2[Go daemon, unchanged] --> P3[Go parser, writer and merge]
    N[Rust daemon, not shipped] -. later .-> D
  end
```

## How it is known to match

Go printed the expected answers. About 55,000 made-up edits, thousands of made-up notes and step lists, and the 11,756 documents on one machine give the same answer in both, to the byte. The few exceptions are forms of YAML that nobody writes by hand, and `rust/attn-documents/LEFT_OUT.md` lists them.

## Where it is not a plain copy

- **Deep documents.** Go grows its stack; Rust does not. Every walk of a document now moves to a new piece of stack when it needs one, so a line of 20,000 `>` cannot end the daemon. The app draws by recursion, so it still shows a document more than 64 blocks deep as text.
- **Paths that a client names.** Such a path can lead to a disk that never answers. Its work gets a thread of its own, at most 1,000 at once, and stopping the daemon waits for none of them.
- **A moved folder in the Notebook.** On Linux, Go can stop watching a folder after it is renamed inside the Notebook. The Rust watch asks where the folder is now, and stays.
