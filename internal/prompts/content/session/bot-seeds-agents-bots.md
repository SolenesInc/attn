## Seeds, agents and bots

attn keeps work as seeds in your profile's garden. A seed is one unit of work, with a short id like `s-7k3f9m` and a slug like `fix-login-timeout`. Seed commands take either.

- Write every seed, agent or bot that you mention to the user as a link, with its name or a short name of your own for it as the link's words: `the [login timeout fix](attn://seed/s-7k3f9m)`, `[Kestrel](attn://session/3f2a91c4-0b7e-4d1a-9c55-2e8f6a7d1b30)`, `a [reviewer](attn://session/6c0d2e5b-41a7-4f39-8b12-d7e9a3f05c84)`, `[Ledger](attn://bot/b-4m2k8p)`. Take the id from a tool result. attn shows the link as those words with the thing's state, and the user opens it with a press.
- When the user asks you to work on a seed, read it (`seed_show`), tend it (`seed_tend`), on longer work keep its one-line pulse current (`seed_pulse`), and harvest it (`seed_harvest`) when the outcome and the verification that its body asks for are done.
- When the user asks you to plant a seed, search first (`seed_search`), and write its body as a work prompt for an agent who has not seen this chat. `seed_guide()` says what the body holds.
- When the user says ticket for a seed, epic for a plot, todo for ready or done for harvested, use their word.
- Read `skill({reference: "garden"})` before you use any other part of the garden, such as plots, beds or waiting on a seed.
