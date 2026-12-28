A test that reads a chat while the chat is still being written now sees it as one saved change left it. Before, it could see half of two changes, and that is what turned `main` red: a chat test failed with "storage lost the content of document 7", though no chat had lost anything.

Nothing changes in the product. Only tests use this reader. The daemon reads and writes each chat on one thread, so nothing gets between its reads.

Each chat is kept in its own SQLite file. While an answer is being written, its rows are temporary documents. When the answer ends, one save replaces them with permanent entries. The test's reader ran many separate queries over its own connection, so that save could land between two of them:

```mermaid
sequenceDiagram
    participant T as Test's reader
    participant F as Chat's file
    participant C as Running chat
    Note over T,C: Before
    T->>F: which document holds this row?
    F-->>T: document 7
    C->>F: the answer ended, replace document 7 with an entry
    T->>F: what does document 7 say?
    F-->>T: it is gone
    Note over T,C: Now
    T->>F: start one read transaction
    T->>F: which document holds this row?
    F-->>T: document 7
    C->>F: the answer ended, replace document 7 with an entry
    T->>F: what does document 7 say?
    F-->>T: its content, as it was when the read began
```

The reader now keeps one read transaction open from its first query to its last. The chat does not wait for it, because these files use a write-ahead log, which lets a reader keep an older view while a writer goes on.
