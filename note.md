An agent in a chat now writes every seed, agent and bot that it mentions to you as a link, so you see a mark with the thing's state and can open it with a press. Until now only a bot's own chat did that. A terminal agent still writes slugs and ids, because a terminal shows such a link as raw text.

| Where the agent runs | Before | Now |
|---|---|---|
| A terminal | slug and id | slug and id |
| A chat, a bot's routine run included | slug and id | link |
| A bot's own chat | link | link |

One content file holds the rule for links. The bot's section and the garden rules both use it, so the two cannot drift apart.

A chat reads the new words when attn next starts or resumes its agent. Some chats that already had a turn keep the earlier words until a later compaction or instruction change.
