A bot can now change its own description and instructions, and you can take a change back. Each change, by the bot or by you, shows in the bot's chat as a card with the changed lines and **Revert**; `attn bot revert` does the same. Every bot also gets a shared standing text on how to work and write. All of it is behind `bots_enabled`, which is off by default.

![A change of a bot's instructions, applied, reverted, and changed since](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3db018893a905f16badf6432b2a5aea9b00a19281977bbf3d21853f321662b62.png)

![A real Claude changes its own instructions from a chat request](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6881c4a28a9b3d281a5f618cb1b080e177beb46c5d5340c4fb779f0f56592531.png)

Known gap, to be fixed in a commit of its own: after you revert a rule that the bot saved from your chat request, the bot can keep following that request, because it is still in the conversation.
