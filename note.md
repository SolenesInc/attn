The Sessions module now draws the Bots section, with the same code as attn's own sidebar: the section with its +, each bot's row, and the card that names a new bot. In every state compared (at rest, selected, unread, hovered, no bots, and each state of the card) its picture matches attn's own, and the rows slide the same way when the card opens.

![The name card opening and closing in the Sessions module](https://land-feed.caketroll.cloud/m/SolenesInc/attn/930b2c2ee1e2223cbeeb6cc4299379a0dc4733635eb489dfec610d60e2b166da.gif)

![A refused name](https://land-feed.caketroll.cloud/m/SolenesInc/attn/02f3e209a5e632e776ca91763631635af829be14a14b03aa99c064d3c007683e.png)

For module authors: `ui.monogram`, `ui.botRow`, `ui.nameCard`, and a `control` on `ui.head`. attn keeps the card's state, which a screen reads as `bot_maker`; `bot.new` without a name opens the card and `bot.cancel` closes it.

This part reaches every module screen: what a command changes in attn now draws at once and animates. Before, it waited for the next frame something else asked for, and snapped into place.

The card stands only in the sidebar. A Sessions screen in a tile opens it there, so two cards never compete for the keyboard.

All of it is behind `modules_enabled`, except that pressing Make in attn's own card now returns the keyboard to the name field at once instead of when the answer comes.
