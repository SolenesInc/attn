A bot can now have **routines**: prompts it runs on a schedule, or once at a set time (behind `bots_enabled`).

Each routine has a chat of its own that no list shows. When a run ends with something to say, the bot gets it as a note in the bot chat and decides whether to tell you. A quiet run (`NO_REPLY`) hands over nothing. A result is handed over once, even if you stop the bot or attn restarts in between.

```
attn routine new --bot Ledger --name "Morning check-in" --cron "30 8 * * 1-5" --prompt "…"
attn routine ls | show | set | run | revert | remove
```

The bot's page and the cards for routines come next (plan `s-5taq9k`, units 4 and 5).

One fix reaches **every automation**: a cron schedule now counts from the moment you save it. Before, an automation saved seconds before its time skipped the run it had just shown as its next.
