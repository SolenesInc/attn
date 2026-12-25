The Rust daemon can now serve your documents: Notebook notes and attn docs that several editors type in at once, the marks and comments on them, agents' edits, and the journal. Nobody uses it yet. The app still runs the Go daemon, and this daemon ships in no release.

Several editors of one note stay in step because one task owns each open note. Every change goes through that task, which puts it in order, saves it, and only then tells the others. A change that another program makes to the file joins as an unreviewed edit.

```mermaid
sequenceDiagram
  participant A as Editor A
  participant N as Open note (one task)
  participant F as File
  participant B as Editor B
  A->>N: types, based on revision 4
  N->>N: fits it to revision 6, saves it as 7
  N-->>A: revision 7
  N-->>B: revision 7
  N->>F: writes the text a moment later
  F-->>N: another program changed the file
  N-->>A: its change, as an unreviewed edit
  N-->>B: its change, as an unreviewed edit
```

An attn doc works on blocks instead of text. Each open one has a lock that is held until its file is written, so editors always get revisions in order.

One thing differs on purpose. A file that is not UTF-8, such as an old Latin-1 note, cannot be opened for editing, because attn would write it back with other bytes. Reading, copying and exporting it still work, and mark the odd bytes.

Some parts wait for the features that own them, and say so when asked: files outside the Notebook, files on other machines, seeds, rewording by a model, and sending annotations to an agent. Syncing the Notebook between machines is not converted, so each machine keeps its own.
