Two edits made at the same moment in a doc no longer lose text in the two cases below. Everybody ends with the same document.

**Moving a block out of a toggle while somebody retypes its new home.** You drag "Keep" out of one toggle into another and delete the first toggle. At the same moment, somebody turns the second toggle into a heading. Before, "Keep" vanished in one order of arrival, and in the other order the edit failed with `block "b2" not found`. Now "Keep" stands under the heading in both.

```mermaid
sequenceDiagram
    participant A as You
    participant D as Merge of the two edits
    participant B as Somebody else
    A->>D: move "Keep" into toggle 2, delete toggle 1
    B->>D: make toggle 2 a heading
    Note over D: Before: "Keep" stepped back into toggle 1<br/>while toggle 2 changed, and went with it
    Note over D: Now: "Keep" waits at the end of the document<br/>while toggle 2 changes, then moves in
    D-->>A: heading holding "Keep"
    D-->>B: heading holding "Keep"
```

To change a block's type, the merge swaps the whole block, and a block that somebody just moved in has to stand somewhere else during the swap. It used to go back to its old parent. That fails when the same person deletes the old parent next. When the new home cannot hold other blocks, such as a divider, the block goes back to where it stood before the move.

**Typing after Enter in an empty line of a toggle.** The Rust copy of the merge dropped the new line's text when somebody else turned that empty line into a divider in an edit that does not say what the text was before. The Go and phone copies kept it. All three keep it now.

The merge exists in Go, Rust and TypeScript, and the three must agree or people see different documents. In a comparison of 120,000 random pairs of edits, in both orders, they gave the same result every time.

Other pairs of edits still lose a block or end in two different documents, for example when one person joins a line into a toggle that the other turns into a divider. They did so before this change too, and are listed on the seed `s-3b732m`.
