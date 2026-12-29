# A bot's details open from an "i" in its chat, in a tile with the bot's name

A bot is an agent that you message like a person. The header of its chat had a button "Page". Now it has an "i" in a circle at its right end:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1c1d13a020e05910b67628df001328fb2e66f547ced1c127c263a8a9ec4fba07.png)

It opens the bot's profile, instructions and routines beside the chat. When they are open already, the press goes to them instead of opening them twice. Rest the pointer on it and it says "Open Iris's details".

The tile was named after the part of attn that draws it. Now its title is the bot's name, on its header, on the shelf at the top and in the sidebar, and it changes when you rename the bot. Look at the title of the tile on the right:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/de3d3d9eaa6a6ac84a5db33447b98080365b0d4ddbe87926fb15063ee0dbec24.png)

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7b1484e4a515a101e75b28b1ce83ed9fa161e22f0506b15e786418549f323ee8.png)

An agent that lists the tiles sees whose details each tile shows:

```text
before  bots/page
after   bots/page Iris
```

The tile keeps the bot's id, not its name, and looks the name up each time. So a rename needs no change to the tile, and the details of a bot that was removed go back to the plain name.

Next comes a tab that lists the workers that a bot started.
