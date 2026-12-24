A bot now writes each seed, agent or other bot it mentions as a link, so its message shows the thing's name with its state beside it, and a press opens it. Until now a bot followed the rules every agent gets, which have it write a slug and an id.

In a bot's own chat, attn's general garden rules are gone from what the bot reads when it starts. A shorter section, "Seeds, agents and bots", stands in their place:

```diff
- To the user, say the slug: `mermaid-rendered-grid` (`s-7k3f9m`) on first mention, then the slug alone.
+ Write every seed, agent or bot that you mention to the user as a link, with its name
+ or a short name of your own for it as the link's words:
+ the [login timeout fix](attn://seed/s-7k3f9m)
```

The section also says how to work on a seed or plant one when the user asks, and sends the bot to the garden reference for the rest. The bot is told to leave out "bare ids" where it read "internal IDs", because an id inside a link is now wanted.

```mermaid
flowchart LR
  S[A session starts] --> Q{Is it a bot's own chat?}
  Q -- yes --> B["Seeds, agents and bots: write links"]
  Q -- "no: a routine's run, or any other agent" --> G["The garden: the rules as before"]
```

A routine's run works out of the user's sight and hands its result to the bot, so it keeps the general rules.
