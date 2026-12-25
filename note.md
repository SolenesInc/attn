# Each outside write of an open note is in its file once

A note that is open in attn can be written by the user and by other programs, such as an agent, at the same time. attn takes the outside write into its document, then writes the merged text to the file. Before this change, an outside write could go in twice when attn could not write the merged text at once, for example because the file changed again first or its folder was read-only.

**Cause.** After taking in an outside write, attn still compared the next one with the text it had last written itself. The first outside write was then part of the difference a second time.

```mermaid
flowchart LR
  F["fileText: what the file held when attn last read or wrote it"] -->|unwritten: ops not in the file yet| D["doc.Text: what the editors show"]
  O["next outside write"] -->|compared with fileText only| F
```

**Change.** `fileText` now moves to the outside text as soon as attn takes it in, and `unwritten` keeps the changes that lead from there to the document. A new outside write is compared with `fileText` and carried over `unwritten` (`livedoc.TransformBoth`).

**Closing and restarting.** The stored row now also keeps how its text became the outside text (`outside` in the reconcile state). Before, reopening a note whose merged text had not reached its file could double the outside write or delete what the user typed. A row from the previous version has no `outside`; it still loads correctly while the file holds the text that was taken in.

**Left as it is.** If attn stops between taking in a write and storing it, a further outside write before the restart can still be compared with an older text.

**Tests.** `TestEachTextOfTheUserAndTwoOutsideWritersIsInTheFileOnce` runs 49 orders of writes by a user and two outside writers, with writes that succeed and writes that are refused. `TestANoteReopenedBeforeItsFileHoldsAnOutsideWriteKeepsEachTextOnce` covers the restart. Both fail without the change.
