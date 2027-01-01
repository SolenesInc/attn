# Press an ID to copy it

Press the letters of an agent's or a seed's ID in the app, and its short ID is on your clipboard. A small label rises over the letters and says "Session id copied" or "Seed id copied". If the clipboard refuses, it says "Couldn't copy". The label leaves after two seconds and moves nothing around it.

It works in a tile's header, in the garden's rows, cards and seed pages, in an agent's card, in an ask's header, in Manage crew, and in the Analytics and Machines settings. The sidebar stays as it was: a press there is still a press on the row.

The clip copies a seed's ID from its menu, opens the seed from the same menu, then copies an agent's ID from its header:

![Copying a seed's ID from a garden row and an agent's ID from its header](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c5dbffcad0736076d07eb665c5f3a9149acd1fb33842f60f220e8f10da187864.mp4)

An ID often names something that is somewhere else, so opening it is one step away:

| What you do | In an agent's own header | Everywhere else |
| --- | --- | --- |
| Press, Enter or Space | copies | copies |
| Press with ⌘ or Ctrl held | copies | opens the agent or seed |
| Right-click, Menu key or Shift+F10 | Copy ID | Copy ID, and Open agent or Open seed |

The label waits for the clipboard's real answer. When you copy twice in a row, only the later copy is answered, and switching profile drops the answer.

## Right-click menus now show on Linux

Checking this on Linux showed that none of the app's native right-click menus had ever appeared there. The app handed each menu to the system, and Linux has no such menus, so nothing happened. The window now draws the menu itself. That brings the menus for links, browser tabs, favorites, terminals, selected text and text fields to Linux as well. macOS keeps its own menus.

```mermaid
flowchart LR
  press[Right-click] --> ask[The app asks for a menu]
  ask -->|macOS| native[The system shows it]
  ask -->|Linux| window[The window draws it]
```

This is the same press on macOS, with the system's menu on the right:

![Copying and the menu on macOS, in the header and in the garden](https://land-feed.caketroll.cloud/m/SolenesInc/attn/176ea230bba75279fdf376f748faf342cc7772bc4463e83887f90af9bdb8edcb.png)

## A seed named by its slug

Two seeds can share a slug. A terminal used to link such a slug to the newest one. It now links a slug only while exactly one seed has it, so a press never copies or opens the wrong seed.

IDs in Markdown text and in terminal output still open when pressed. They get the same copying next. This answers SolenesInc/attn#953 for the desktop app's own fields.
