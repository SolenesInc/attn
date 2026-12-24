# A bot now reads "Removed", "Restored" and "Added" when others change its routines or instructions

A bot has instructions and routines, and the user can change both, or revert what the bot changed. attn then tells the bot which lines changed. That text used to say "Taken out:", "Put back:" and "Put in:". It now says "Removed:", "Restored:" and "Added:", which is how people talk about a change.

The user asked a bot named Atlas to move its morning check-in to 07:00 and to list the open orders too, and then reverted the change. The next run of the check-in now reads this:

```
attn: The user reverted the last change to this routine.
Removed:
Morning check-in · Weekdays at 07:00, Denver time
4. Run `shop-orders list` in a shell to get the orders waiting to be packed.
Restored:
Morning check-in · Weekdays at 08:30, Denver time
What was removed no longer applies, even if the user asked for it before the change.
```

The note about changed instructions uses the same words. When a bot gets the text, and which lines it lists, are as before.

Only the bot reads these texts. The change cards that the user sees in the chat are the same.
