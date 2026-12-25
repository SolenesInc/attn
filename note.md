Text you type in an attn doc now survives when an agent or another window replaces, deletes or splits the same blocks at the same moment. Before, three such pairs could drop the typed text without a word, or leave two windows showing different documents.

- You type in an item inside a section while an agent rewrites the section and keeps the item. Your text stays in the item. This now also covers quotes and callouts.
- You join two paragraphs while someone deletes one of them. The text of the other paragraph stays, with what you typed after the join.
- You press Enter and type while someone turns the paragraph into a divider or an image. The new line stays below it.

```mermaid
sequenceDiagram
    participant You
    participant Daemon
    participant Agent
    Note over You,Agent: Toggle "Title" holds the item "Kid"
    You->>Daemon: type " typed" in "Kid"
    Agent->>Daemon: replace the toggle, made before your typing arrived
    Daemon->>Daemon: move your typing into the replacement
    Daemon-->>You: new title, item "Kid typed"
    Daemon-->>Agent: new title, item "Kid typed"
```

Every edit is adjusted against the edits it did not know about. A replace carries a whole block with everything inside it, so it used to overwrite an item that somebody had just typed in. Now the adjustment applies your edit to the copy inside the replace. To place the text when the agent also reworded the item, a saved replace records the old text of each kept item that it changed, in an optional field named `old_texts`. Saved edits without that field still work.

Go, Rust and TypeScript each hold a copy of this logic, for the daemon, the app and the phone. All three read the same set of example cases, so they give the same document.

Some limits stay as they were. Text typed in a block that somebody else deletes, or turns into a divider, is still dropped. A block that you indent into a section while an agent replaces that section can still be lost.
