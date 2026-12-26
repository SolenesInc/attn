# A bot's chat now shows only what the bot sends you

In a home that never set `bot_chat_shows`, a bot's chat now shows only the messages the bot sends with its `say` tool. Its other text sits with the steps under "Worked for". Before, every line a bot wrote while it worked showed as a message.

For example, a bot asked to pay the rent writes three things in one turn:

| What the bot does | Before (`all`) | Now (`sent`) |
|---|---|---|
| writes "Looking up the rent." | a message | under "Worked for" |
| sends "I paid the rent." with `say` | a message | a message |
| writes "I told them." | a message | under "Worked for" |

- When a bot ends a turn by itself without sending anything or showing a card of its own, its last text still shows.
- A home that already chose a value keeps it, and turns that are over keep showing as they did.
- An idle bot's agent restarts once to pick up the new default. If its harness cannot resume the session, the bot keeps `all` until its agent next starts.

To see every text again: `attn settings set bot_chat_shows all`.
