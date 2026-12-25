A passage edit can now add a list item after the item it edits. Before, the new item was folded into the old one, or was lost without an error.

Agents change plans with `attn seed edit --old --new`, which replaces one passage in the text. To add a decision they give the last sentence of an item as the old text, and that sentence plus a new line that starts with `- ` as the new text. On 21 December such an edit dropped a whole 1,620-byte decision from a plan.

This is the same edit before and after, with a short new item and with one that holds code:

```text
old: It holds.
new: It holds.
     - D44. A test item.

before                          after
- D43. Read it. It holds.\      - D43. Read it. It holds.
  - D44. A test item.           - D44. A test item.

new: It holds.
     - D44. Keep the `tile`.

before                          after
- D43. Read it. It holds.\      - D43. Read it. It holds.
                                - D44. Keep the `tile`.
```

attn keeps a plan as blocks, such as paragraphs and list items. It used to read the new text as part of the block that held the old text, and a block's text cannot hold another list item. Now it first checks whether the new text starts a block of its own:

```mermaid
flowchart TD
  A[Passage edit] --> B{Does the new text start a block?}
  B -- no --> C[Change the text inside the block]
  B -- yes --> D[Replace the passage in the exported text]
  D --> E[Read the changed part as blocks again]
  E --> F[Keep every old item whose text did not change]
```

The last step matters because Markdown cannot hold everything that a block does, such as a colour. The items around the new one keep their colours, nested blocks and ids.

An edit that puts code or bold into a sentence also stops eating the space before the next code span, as in "If`journalctl` shows".

The edit follows the text as Markdown reads it. An item added after the first line of an item with nested children takes over those children. Inside a column or a toggle, adding a list item is still refused.

The Go and the Rust daemon both have the change.
