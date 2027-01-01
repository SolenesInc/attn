# Copy an ID from a module, a card or a surface

A seed or agent ID that a module, a chat card or a surface shows now works like an ID anywhere else in attn. On the desktop, a click on `s-3srm71` copies it, Cmd-click (Ctrl-click on Linux) opens the seed, and a right-click offers both. The script that drew the text needs no change.

The picture shows one script on Linux and macOS: the copied message, the menu, and the seed that Cmd-click opened. It also shows the same script in the sidebar, where a click on an ID stays a click on its row.

![The desktop](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d70561be7bd377310127623cc40051e84b683e1845bcf75f91e9419251b35607.png)

## An ID inside a button

On the desktop, a click on the ID in "Review s-3srm71 first" copies the ID and does not press the button. A click on the other words presses it.

A finger covers the whole button, so on a phone a tap still presses it. Touch and hold to get **Copy ID**. The picture sets the design prototype, on the left, beside iOS and Android. Blank cells were not captured.

![The phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b03fdbd4dc99d7cfe19037be346ae7d91d3390119ccb4355673e66e116b11377.png)

## How it works

A script hands attn plain text. The app that draws the text finds the IDs in it and answers a press on one itself, so the script never hears that press.

```mermaid
flowchart LR
  S[Module script or surface] -->|text| H[App that draws it]
  H -->|finds IDs| T[Text on screen]
  T -->|press on an ID| A[Copy or open]
  T -->|press on other words| S
```

Text fields, and anything a script lets you drag by its own handler, keep their presses to themselves.

## The keyboard

Moving to a tile puts the keyboard on its first control, not on an ID in the heading above it. Tab reaches the IDs once the keyboard is in that tile. Three cases still go wrong:

- In a Markdown paragraph above the first control, an ID followed by a link takes the keyboard.
- When a script focuses a group whose first item is an ID, the ID takes the keyboard.
- Tab from the title bar or the sidebar into a tile you have not used yet passes over its IDs until it reaches a control.
