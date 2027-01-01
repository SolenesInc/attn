# Copy an ID from a chat, an ask or a document by pressing it

Press the letters of an agent's or a seed's ID in a chat, an ask, a seed, a review or a saved document, and its short ID is on your clipboard. Before, that press opened the agent or the seed, so the only way to get the ID was to select it with care.

Opening is still one press away. Press the small mark before the ID, or a link that names the thing in words, such as **the fix**. ⌘-click (Ctrl-click on Linux) opens from the letters too.

In this clip, the letters are pressed, then the menu copies, then Ctrl-click opens the seed beside the question.

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/64fa073b1200cbc78e4c76595241e3202db156600ac3838d92b2d7d94807bb49.mp4)

An ID inside a choice works the same way, and pressing it does not pick the choice. Right-click, or the Menu key with the keyboard on the ID, offers **Copy ID** and **Open seed** or **Open agent**. A full session ID that wraps over two lines copies its short form from either line. On macOS, after a press and with the menu open:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c666dcc53860cd963c4cbe81fb9d6bdd9f931795574866461276a70b5fe894e6.png)

## What a press does

```mermaid
flowchart TD
  P[Press in a text] --> W{What is under it?}
  W -- letters of an ID --> M{Cmd or Ctrl held?}
  M -- no --> C[Copy the short ID]
  M -- yes --> O[Open it]
  W -- the mark, or a name that links to it --> O
  W -- the gap between them, or plain words --> N[As before, nothing or pick the choice]
```

A link keeps its own destination. If its words are the ID of something else, a press opens where the link goes and never copies an ID that is not the one it names.

Some places differ on purpose:

- In a document you are editing, a click still places the cursor. ⌘-click and the menu work there.
- A slug that two seeds share stays plain text, because a press could not know which one you meant.
- The sidebar is unchanged.

Dragging across an ID still selects the text exactly as written. A text at rest costs nothing, because attn looks up where the IDs are only when a press comes.

Two older faults on the same path are fixed. IDs in the choices of an ask you had already answered did nothing. And after you selected words in a chat, moving back to it from the keyboard left its composer without the keyboard.
