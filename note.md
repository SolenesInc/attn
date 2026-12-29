# Keep the three dots on the phone while a bot's chat compacts

In a bot's chat on the phone, the three dots below the bot's last words now stay while the chat compacts, if the turn is one that the user wrote in. The computer already does this; the phone took the dots away until the compaction was over.

| The chat compacts | Before | Now |
|---|---|---|
| in a turn that the user wrote in | no dots | dots |
| after that turn has ended | no dots | no dots |

The rule is `replyComes` in `mobile/core/src/chat/items.ts`, and it now reads the states `working` and `compacting` as `talk::working` does on the computer.

**Checked:** `items.test.ts` with a case for each row of the table, and `Bots.play.test.ts`.
