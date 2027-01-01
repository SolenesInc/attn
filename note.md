# A bot's chat shows only the conversation

A bot is a permanent agent you message like a person. Its chat no longer tells you which agent, model or permission mode runs it, on the computer or the phone.

Before, the chat had lines about the model and the permission mode, and a permission menu in the message box:

![Before: a model line, a permission line and the permission menu](https://land-feed.caketroll.cloud/m/SolenesInc/attn/485d3c54d49111575bff07de0f978892494bcaa05a97bc5a1c1c3d4047bb29f2.png)

Now it has the messages and what needs you:

![After: only messages and the approval card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e0033a082237d4394dbe9cc69c545b7e39a195d68f1b69a85c99fdc876ea50c3.png)

The phone shows the same conversation:

![The same chat on the phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/51da5d3ac9af01915fe72789062f7f936de9535531d3b6b5b7005f7143d0d023.png)

The Profile tab of the bot's page holds those controls. It names the agent beside the model, and it gained the permission mode. The shortcut that opens the permission menu in other chats leads here from a bot's chat:

![The Profile tab with the permission menu open](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e5fd3f903c85d813bc8fe19f3777d9d722584e1c609778e4326ca03377edb401.png)

```mermaid
flowchart LR
  D[Daemon builds the bot's timeline] -->|messages, cards, errors| C[Bot's chat on computer and phone]
  D -.->|left out: model and mode lines| X[Not shown]
  P[Profile tab] -->|changes| S[Agent, model, permission mode]
```

The daemon leaves the lines out, so both apps follow, and lines from before this change go too. One line stays: when the agent refuses a permission mode, the chat still says so, because you would otherwise think the change took effect.

On the computer, the context and weekly limit meters also left the message box of a bot's chat. The pictures do not show that, because the stand-in agent reports no usage.

Errors look as they did, and an error can still name the agent. A bot's workers' chats and ordinary chats are unchanged.

Modules can now read a chat's permission mode and open its menu (module API 4, Home Gateway API 64). The bot page is a module and uses both.
