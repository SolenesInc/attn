# A message that no agent read comes back to the message box

When a chat's agent could not start, or ended before it read your message, the chat kept the message as if it was sent. It never arrived, and nothing said so. Now the message comes back to the message box with its pictures, in front of anything you typed since, and it leaves the chat. attn sends nothing by itself: you change the message or the model, and press Enter.

Here the message "Match this picture" waits while its agent starts, and "Use Vitest." is typed meanwhile:

![The message waits above the message box, which holds newly typed words](https://land-feed.caketroll.cloud/m/SolenesInc/attn/07dfe50ba202f6705cbf78df538a35cf10cd1560b3a8189ad9b827ff78deadf0.png)

The agent does not start. The message and its picture are back, in front of the new words, and the chat keeps only the failure:

![The message, its picture and the new words stand together in the message box](https://land-feed.caketroll.cloud/m/SolenesInc/attn/92010dd125873b179301434ebd240bb0c08f12f54b2e969e8cafb9749e8cd380.png)

One Enter sends all of it, once:

![The chat shows one message with the picture and both texts, and the reply](https://land-feed.caketroll.cloud/m/SolenesInc/attn/120373237acfa887ff27d5cbd8aa2a918d468b5310f5a08fe7d4eb87bddce6ba.png)

## How the words get back

The machine that runs the chat may not be the one that keeps your unsent text. So the chat's log records the words as owed until the home has stored them.

```mermaid
sequenceDiagram
    participant P as Person
    participant H as Home (keeps unsent text)
    participant C as Chat log
    participant A as Agent
    P->>C: sends a message
    C-xA: agent does not start, or ends before it reads
    C->>C: message leaves the chat, words are owed
    C->>H: put these words back
    H->>H: words + what was typed since, once per message
    H-->>C: stored
    C->>C: nothing is owed
    H-->>P: message box shows the words
```

If the home cannot store the words, for example because its disk is full, the chat still owes them. They come back when attn starts again or with your next message.

An open app may save the text it had before the words came back. Each return starts a new range of version numbers for the unsent text, so attn can tell from the number that such a save did not know about the words. It then puts the saved text behind the words instead of over them.

## Boundaries

- Only what a person wrote in a chat or as review comments comes back. Messages from attn and from other agents never enter your message box: they become unread again, as before.
- A failed `/compact` has no words, so nothing comes back.
- When two apps edit the same unsent text at once, the last one to save wins, as before.
- The phone uses the same unsent text. It was not tried live with this change.
