# A bot can choose what you read in its chat

A bot writes several texts while it works, and only some are for you. The home setting `bot_chat_shows` already
decided whether a bot's chat shows every text (`all`, still the default) or the newest one of a turn (`last`). Its third
value, `sent`, now works: a bot's agent that starts under it gets a tool, `say`, and what it sends with `say` is a
message in your chat. Every other text folds into the "Worked for …" row, also while the bot still works.

One turn, from a run with a stand-in agent. The bot writes "Looking it up first.", sends two messages, and writes "I have
told them.":

| What the bot did | Where you see it |
| --- | --- |
| wrote "Looking it up first." | in the work row |
| `say("The rent is **paid**.")` | a message |
| `say("")` | refused: "markdown is empty" |
| `say("Next one is due on 1 January.")` | a message, and the bot's line in the sidebar |
| wrote "I have told them." | in the work row |

A turn that sends nothing does not leave you with an empty chat:

```mermaid
flowchart TD
  E[The turn ends] --> S{Did the bot send with say?}
  S -- yes --> M[What it sent shows]
  S -- no --> C{Did it ask a question or place a card for you?}
  C -- yes --> K[The card shows, with no text]
  C -- no --> N[Its newest text shows]
```

attn's own record of a change, such as "Made the routine …", is not a card the bot placed for you, so the bot's text shows
beside it. Cards now carry which of the two they are.

Only a bot's own chat whose agent started with `sent` is offered `say`. For a bot under another value, a routine's run or
any other agent, it does not exist, in scripts either. Changing the setting restarts an idle bot's agent, so its tools and
its chat always go by the same value.

## The phone rings once for a failed routine

When a routine failed, its card rang the phone. If you then opened the chat, wrote to the bot and left, and the bot's turn
ended with nothing to show, the phone rang again with the same card. A card that no turn was open for is now old news once
a later turn that shows something has ended. A card placed while the bot works still rings when that turn ends.
