# A bot whose agent does not start is made all the same

You make a bot, and its agent cannot start. Until now attn threw the bot away and put the error in the sidebar's small form. Now the bot is made: the form closes, the bot's chat opens, and the chat shows what failed, with **Retry**.

Look at the card in the new bot's chat, and at the pink dot on its row:

![A new bot named Quill whose agent did not start](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6dc1c79e898d4150f0ba1016bd6f36ff7820bd16f39b2fa05de5e46ae4c6db5c.png)

**Retry** starts the agent without sending a message. When it fails again, the same card shows the newest error, so cards do not pile up. When it works, the card stays in the history without its button and the dot goes grey:

![The chat after a Retry that worked](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1e1693f47c49d18c5d6f728d7530500fb51165359281907a1939b9a870de9736.png)

An error from before the bot exists, such as a name that is taken, still shows in the form and makes nothing.

```mermaid
flowchart TD
  make["Make a bot"] --> check{"Name and folder fine?"}
  check -- no --> form["Error in the form, nothing made"]
  check -- yes --> bot["Bot, chat and folder made"]
  bot --> start{"Agent starts?"}
  start -- yes --> idle["Grey dot"]
  start -- no --> card["Card in the chat, pink dot"]
  card -- "Retry or a message" --> start
```

## The dot waits for you

A bot's dot now takes the colour of "waiting for you" whenever its agent did not start: for a new bot, for a message, and for a run of one of its routines. It keeps that colour when you look at the chat and when attn restarts, until an agent of the bot starts.

Here a routine's run did not start, and neither did the agent for the message after it. The dot on Tally's row is pink for both:

![A routine's line that did not start, and a later message's card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bb7634ca009114154ce6cc5a57698351bc8fca77f88253b08d7ceda2da874f3f.png)

A bot can also wait because it asked you something. A routine that starts in the background leaves that alone. And while the bot's own chat ends in a failure, a routine that starts well does not clear the dot either, because your message is still unanswered.

## From a shell or an agent

`attn bot new` succeeds and says what happened:

```text
Tally (b-ndybwc)
chat: ce529cfd-7313-417c-8449-860a4938c11f
folder: …/bots/tally
did not start: attn cannot read its key for agent tools: open …/agent-key: permission denied
a message to it tries again
```

Agents read the same reason in the answer's `not_started` field.

## On the phone

The line in the chat names the bot, "Tally did not start: …". Continue goes away after a retry that started the agent. When a routine's run did not start, the push still carries the run's own words.

## What stays as it was

An agent that starts and only then refuses to work, such as one that is signed out, shows its error at the first message and not when the bot is made.
