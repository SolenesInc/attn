A module can now make one of attn's own parts the whole of its title bar screen, and that part works. Hovering a waiting pill that stands alone opens the list of waiting agents below it:

![A waiting pill alone in a module's title bar screen, with attn's list of waiting agents open below it](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3182ec26852b422b24ffb0d9f6663ce8a80d0a53d35a4b61b480f6859ae3dbd4.png)

Before, nothing appeared unless the script put a row around the pill. attn draws the outermost element of a screen under a name of its own. Whatever wanted to open beside that element looked for the name in the script, found nothing, and was not drawn.

The same gap hid more than the lists. An agent row's card, popovers, menus and the snooze menu did not show beside a screen's outermost element. A menu still held the keyboard while nobody could see it. A tile dropped on a desktop chip that stands alone did not move to that desktop.

Here a menu opens below the outermost row of its screen:

![A menu open below the text that is the whole of a module's title bar screen](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8ae84f0b8f02b37a0d7619ffd6d8807143a31431f169b6f9e5b498fe0e7e7e00.png)

All of these now ask one place which name a part was drawn under, and that place knows the outermost element.

```mermaid
flowchart LR
  A[List, card, popover, menu or dropped tile] -->|the part's name in the script| B[The screen's lookup]
  B -->|outermost element| C[The name attn gave it]
  B -->|whole row of a list| D[The row's name]
  B -->|any other part| E[The name in the script]
```

A script builds its popovers and menus before its outermost element is finished. So attn now holds them until the screen is drawn, then places them.

Modules are still behind the experimental `modules_enabled` setting.
