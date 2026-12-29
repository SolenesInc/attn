# A press on a bot's question goes to its card, from everywhere

A question of a bot, of its worker or of its routine is answered on its card in the bot's chat. Until now only the header of that chat went there. Every other press opened the Asks panel.

```mermaid
flowchart LR
  A["Home, Workers tab, agent marks, agent card, Answer in a preview, asks.show in a module"] --> B{"open question of a bot,<br/>its worker or its routine?"}
  B -- yes --> C["the bot's chat opens,<br/>also when it was closed"] --> D["its card is in sight,<br/>the border lights up"]
  C -- no card there --> E["Asks panel"]
  B -- no --> E
```

The title bar's button, the shortcut and the palette open the Asks panel as before.

Two smaller changes come along. The larger card, such as one with two questions, has the routine's name above its title. And a card that the chat scrolls to stands 24 px under the header, instead of 4.

![A routine's question with two parts, dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/803298f512ec6db26e197b0330110e5f41282fabdbce4dbc4967ae7c665fd0f2.png)

![A routine's question with two parts, light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3fb027db0fcb0b18f34d31f0c23a4dfe6b1a7fc538fbaedea6a70fd647c78b96.png)
