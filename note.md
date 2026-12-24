# A bot is told when someone else changes its routines

A bot runs routines: jobs on a schedule, such as reading the new mail every morning. The bot can change a routine when the user asks, and the user can revert that change. Until now, the routine's next run was told about the revert, but the bot that talks with the user was not. So it went on doing what the user had just taken back.

Now the next message that reaches the bot starts with a short note. It says what was removed and what was restored. The user sees nothing new in the chat.

Here is one real case. The user asks a bot named Atlas to have the morning check-in list the orders waiting to be packed, and then reverts that. When the next check-in reports a mail, Atlas now reads this first (shortened):

```
The user reverted the last change to your routine "Morning check-in".
Removed:
Morning check-in · Weekdays at 07:00, Denver time
4. Run `shop-orders list` in a shell to get the orders waiting to be packed.
Restored:
Morning check-in · Weekdays at 08:30, Denver time
What was removed no longer applies, even if the user asked for it before the change.
```

We gave 16 real Claude agents this same moment, 8 without the note and 8 with it:

| Bots | Opened the order list | Listed the orders to the user |
|---|---|---|
| Without the note, Opus | 4 of 4 | 4 of 4 |
| Without the note, Sonnet | 4 of 4 | 3 of 4 |
| With the note, Opus | 0 of 4 | 0 of 4 |
| With the note, Sonnet | 3 of 4 | 0 of 4 |

Three Sonnet bots with the note still opened the order list. Two of them mentioned it for something else, a customer's replacement tray. Four bots in each group is a small sample.

## How it works

Every change of a routine is already a card in the bot's chat. With each message that attn sends to the bot, it now stores how far down those cards the bot has been told. Before the next message, attn looks at the newer cards and writes one note for each routine that someone else changed.

```mermaid
sequenceDiagram
    participant U as User
    participant A as attn
    participant B as Bot
    U->>A: Revert the bot's change
    A->>A: Place a change card in the bot's chat
    U->>A: Next message
    A->>A: Compare the cards with what the bot was told
    A->>B: Note on the revert, then the message
    A->>A: Store that the bot was told up to this card
```

Because the mark is stored, the note comes once, also after a restart. An agent of another make that takes over the chat gets it if it has not read it yet.

## Where it stops

- If nothing of the change is left, for example after the user reverts twice, there is no note.
- Making a routine, or turning one on or off, gives no note.
- After the update, a chat starts its mark at its next message, so the bot is not told of older changes.
