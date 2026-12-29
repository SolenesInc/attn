# Scroll long chat drafts and format lists after prose

The desktop chat composer grows to eight lines, including wrapped lines. In a short tile it scrolls sooner. Long links wrap without changing what gets sent.

Previously the box stopped growing, but its text kept drawing. Here item 14 runs into the toolbar and the end of the list falls below the window.

![Before, the list overlaps the toolbar](https://land-feed.caketroll.cloud/m/SolenesInc/attn/86b006cd084f786b0ebac3da5fe9f5e57861b5a479a84ea1be0119dc77b09eac.png)

The same draft now shows the last item above Send. At a window height of 420 points, eight lines leave 125 points for the conversation. Ten left about 93.

![After, the last eight items fit above Send](https://land-feed.caketroll.cloud/m/SolenesInc/attn/338ca70ab158b85f378e4f6cd5012099aa9f5c9ef1317dae3e1df8316a7d206f.png)

Only the writing area scrolls as you type. Scroll back to read the first line, then press End to return to the caret.

![Writing and scrolling through a release checklist](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1af47df397a2bac3209487422901d75bdb6d58b3565aa1d59e08a512dc70271c.webm)

## Turn existing lines into lists

At the start of a line, type `-` or `1.` and a space. The shortcut used to require an otherwise empty line. It now keeps the words and their formatting, even when an input method delivers the marker and the words together.

Here Shift+Enter continues a list, ends it on an empty item, then turns a line containing `---` into a divider. Space and Enter also finish a divider.

![Turning existing words into a bullet, adding a divider and numbering the next steps](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fd00006a27c1d7c55f04da9d890562202b641af1da53527355c54c2daa3f345c.webm)

A saved draft records the divider as a `rule` on its own line. The Markdown sent to the agent includes a blank line before `---` so it cannot turn the previous paragraph into a heading. Markers in fenced examples stay literal.

```mermaid
classDiagram
  ChatDraft "1" *-- "0..*" ChatDraftBlock : formatted lines
  class ChatDraft {
    text
    markdown
  }
  class ChatDraftBlock {
    line
    kind
    level
  }
```
