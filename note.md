# Go back to an earlier message in a Claude Code chat

You can now go back to a message you sent earlier in a Claude Code chat, change it and send it again. Claude continues from there and knows nothing of what came after. The turns that left stay in the chat, folded behind a line where they were. **Bring back** swaps them with what came after that line, so you can go between the two as often as you like.

This is off by default, behind the setting `chat_go_back_enabled`. It works in the desktop app and for Claude Code chats. The other agents and the phone come in later steps.

Watch the turns fold as the message moves into the composer, and the line that stays when the new message is sent. At the end, Bring back swaps the two sets of turns. The app drew this clip offscreen, on Linux.

![Going back in a chat, and bringing the turns back](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b98c10b70a7ce815f2928ed9ec5262b939a494e82507d6a5b4157b69943910aa.mp4)

## How it works

Nothing changes until you send. Until then, Cancel or Escape puts the turns and the draft you had back.

When you send, attn stops a run that is under way and starts a copy of the Claude session that ends just before the chosen message. The old session keeps its full memory and is set aside with its turns. Bringing the turns back also brings back that session, so nothing is told to Claude again.

```mermaid
flowchart LR
  subgraph before[Before]
    A1[Turn 1] --> A2[Turn 2] --> A3[Turn 3]
  end
  subgraph after[After going back to turn 2]
    B1[Turn 1] --> D{{Line: 2 turns set aside}} --> N[New turn 2]
    D -.- S[Turns 2 and 3, with their Claude session]
  end
  before --> after
  after -- Bring back swaps S with what follows the line --> after
```

An example: you gave Claude the words PELICAN, WALNUT and GRANITE in three messages and go back to the second. Asked which words it knows, Claude answers PELICAN. After Bring back it answers all three.

Messages of yours that Claude had not read yet return to the composer. Messages from other agents stay in the queue and go to Claude after your new one.

## Limits

- Files are not changed. Going back changes the conversation only.
- A message that joined a run already under way, one that Claude never read, and the first one after another agent had the chat cannot be gone back to. They show no control.

## The Escape key

Escape cancels a message you chose. Pressed twice when it has nothing else to do, it chooses your last message. Otherwise it does what it did before.
