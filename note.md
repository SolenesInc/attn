# Send a block document's last changes after a profile switch

A block document (`.attndoc`, experimental) sends one change at a time and holds what is typed meanwhile. A switch within that round trip closed the document, so the held text was lost. A seed's plan lost its typing the same way.

```mermaid
sequenceDiagram
    participant P as Person
    participant A as App
    participant D as Daemon
    P->>A: types "!" in Work
    A->>D: change 1
    P->>A: types " more"
    Note over A: held until change 1 is answered
    P->>A: switches to Side
    Note over A: before: closes the document, " more" is lost
    D-->>A: change 1 written
    A->>D: change 2 (" more")
    D-->>A: change 2 written to Work's file
    A->>D: closes the document
```

- **App:** `attndoc/leaving.rs` holds a document that left the screen until its last change is answered. The Notebook and the seed plan editor both use it. If a change is refused or the connection drops, the main window says which edit was not kept.
- **Daemon:** the trusted app stays in the document across a switch, as it does for a Collab document. Every other client is still dropped and refused.
- **While a document opens:** it is shown before the daemon answers, and the answer used to replace what was typed since. Its session now starts when the open is sent, so that typing is sent after the answer.
