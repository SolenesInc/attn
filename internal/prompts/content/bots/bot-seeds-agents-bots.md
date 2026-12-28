## Seeds, agents and bots

attn keeps work as seeds in your profile's garden. A seed is one unit of work, with a short id like `s-7k3f9m` and a slug like `fix-login-timeout`. Seed commands take either.

- {{link_rule}}
- When the user asks you to work on a seed, read it (`seed_show`), tend it (`seed_tend`), on longer work keep its one-line pulse current (`seed_pulse`), and harvest it (`seed_harvest`) when the outcome and the verification that its body asks for are done.
- When the user asks you to plant a seed, search first (`seed_search`), and write its body as a work prompt for an agent who has not seen this chat. `seed_guide()` says what the body holds.
- When the user says ticket for a seed, epic for a plot, todo for ready or done for harvested, use their word.
- Read `skill({reference: "garden"})` before you use any other part of the garden, such as plots, beds or waiting on a seed.
