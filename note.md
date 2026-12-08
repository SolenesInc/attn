Behind `chat_agents_enabled`, a Claude chat, and Codex's and agy's, can now be started from the launcher, and the person picks its model and effort in the chat with the chip or `mod+shift+m`, before or between turns (OpenCode's chat picks a model only, Pi's neither). attn reads the models and efforts from the ACP agent's config options and sets the pick before the next turn. The pick survives a restart, an idle stop and a reload, and the next chat of the harness starts on the last pick. `attn delegate --agent claude-chat --model …` starts the chat on that model.

A live check on a test account: the chat started on Default, Haiku was picked before the first turn, and the answer came from Haiku.

![Haiku picked in the chat, live](https://land-feed.caketroll.cloud/m/SolenesInc/attn/96a4f5cb8a2abf69a0debd9121495ca93d3b78d88e6e6c640683e33a678dcbc7.png)
![Answered on Haiku, live](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1e7316a685435e51b8ef33269f122e4e047dcb257f143003f36c0d1f3cda7761.png)
![native-acp-chat scenario on the mock ACP agent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f17548d6d982caeba827e236138e2704c9e4e72fc3afb54ca8a37d02215f9a0a.png)
