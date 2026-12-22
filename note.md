A bot's page has a **Routines** tab: the bot's routines with their last outcome, schedule and switch, one routine with its runs, and a form to make or change one. Until now a routine could only be handled by asking the bot or with `attn routine`.

- Each change of a routine, by the bot, the page or the command line, shows a card in the bot chat with what changed. The newest one has **Revert**, which also brings back a removed routine.
- A run that could not finish leaves one line in the bot chat with why and **Open run**, marks the bot unread and rings the phone. Opening a run shows the routine's chat beside the bot chat.
- The Automations panel leaves routines out.
- For module authors: the data set `automations`, the `routine.*` actions, `agent.open` with `beside`, and `hideLabel` on `ui.switch`.

Two fixes reach beyond routines. A schedule that is switched on again waits for its next time instead of running at once for one it missed while off. A bot chat hidden behind Home no longer counts as seen, so a message there leaves its unread mark.

Bots are experimental, behind `bots_enabled`.

![Making, running, changing, reverting, removing and restoring a routine](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e963e0b058e67759ae7e98312349ef6ce74979a940392d7d8db3e2e156781b3b.mp4)

![A failed run marks the bot unread, and Open run shows its chat](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e56ce558cc5f53b1cbc92bf7b7a93a0a71e7e8898900a721ea4d12059ea9c949.mp4)
