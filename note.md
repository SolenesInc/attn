You can now comment on words inside a Mermaid diagram. Open the diagram, select words in its source, and press the comment icon or ⌘⌥/. The box opens beside the words, the source stays open while you write, and the saved comment shows as an amber ring on the drawn diagram. Opening the diagram again lands at the commented words.

You can also comment on a diagram as a whole without opening it: hover it and press the comment button in its corner.

![Commenting on a whole diagram from its drawing](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4510b94b38c8c3740c25e0ba3d2de6683b323d559d2de71b5bd24f8013f05476.png)

Before, pressing the icon did nothing and said nothing. Because the keyboard was still in the document, a comment typed next replaced the selected word and was saved:

![Before: the comment typed after pressing the icon went into the diagram's source](https://land-feed.caketroll.cloud/m/SolenesInc/attn/58f30f1f6d23516295b42bc86a97b03b3cf50f90e196b30455af9ac6695e52d1.png)

Now the same steps open the box, and the comment ends up on the drawing:

![After: comment on a word inside a diagram](https://land-feed.caketroll.cloud/m/SolenesInc/attn/80bb04c9f4b782a6ea7f37376366e32882778622a1f0940f0ece8112da99803f.mp4)

![The saved comment rings the drawn diagram](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c22c55b22fad1e9a63c8be4ff168f570711b871b5e6cdf5a4fcfa6242c8cbb39.png)

A comment needs a place in the document to hold on to, and attn only looked for that place among the words a document draws. A diagram draws a picture, so none of its source counted. Front matter, dividers, callout titles and link addresses had the same gap, and so did deletions, quick labels and review notes. When the words are not drawn, attn now holds on to them in the document's own text:

```mermaid
flowchart LR
  S[Selected words] --> Q{Does the document draw them?}
  Q -->|yes| D[Anchor in the drawn text, as before]
  Q -->|no| O[Anchor in the document as written]
  D --> A[The agent gets the file, lines and quote]
  O --> A
```

There was a second fault behind the first. A diagram showed its source only while the document had the keyboard, so moving to the comment box would have closed it. A block now stays open while a comment or a menu is on its words.

For the comments in the clip's document, the agent receives the exact lines:

```text
## 1. (lines 10–14) Feedback on: "```mermaid
flowchart LR
...
## 2. (line 13) Feedback on: "Harbour"
> Which harbour? Name it.
```

Review notes work the same way: press `c` on a diagram in a review's brief, and the note now quotes the diagram and rings it.

![A note on a diagram in a review](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c8a42e148762a40911f318d987c0c92db82dd993048d00b32e982ecbad22f505.png)

Pressing a comment button while a comment is half written returns you to it instead of throwing it away.

Two gaps remain. A diagram in a seed still has nothing to select, so it takes no comment there. A comment on a table's or code block's own markup, such as its fence line, shows only while the block is open.
