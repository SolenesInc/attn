On the phone, you can now open a chat as a tree of your messages, look at any place in it, and send from there. Looking changes nothing: the chat stays where it is until you send.

This stays behind the setting `chat_go_back_enabled`, which is off. The chat's home must also be recent enough to know its branches. Without either, the phone chat looks as it did.

## The tree

A chat gets a second branch when you send from an earlier place. From then on, a button in its header says "2 branches" and opens the tree. The branch with your newest message is the straight line, and older branches stand indented. The numbers are the lines that the agent added and removed. Each picture on this page that shows four phones has the agreed prototype first and the app second, dark and then light.

![The tree](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b6b254fc94c7cfe75c3a2d781df9f2b7f7e79731745124ea7f0c1ee359af1d1e.png)

## Sending from another place

Away from the latest place, a panel joins the message field. It says what a send will do before you do it:

- where the message goes: a new branch, or on in an old one
- which files stay as they are, or go back to how they were there
- how many messages the agent forgets, with a button that has it write a summary of them

![The panel with files and a summary](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f26a6e092b0c6a1b4c96d66d0adc088fbe311ede871763f5b2033ff7994a9f9c.png)

The pen under a message makes a new version of it. The phone looks at the place before that message, with its words in the field. ‹ 1/2 › then steps between the versions.

This clip opens the tree, steps between versions, and goes on in an older branch:

![Going on in an older branch](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2fa353e287388d50a400c8d9613cfb098f2aa9928b9a35d40da074fedb90186a.mp4)

```mermaid
stateDiagram-v2
  Latest: At the latest place
  Looking: Looking at another place
  Sent: Sent from there
  Latest --> Looking: tap in the tree, ‹ ›, or the pen
  Looking --> Latest: Back to latest
  Looking --> Sent: Send
  Sent --> Latest: the chat went on from there
  Sent --> Looking: refused, with your words, files and summary kept
```

The home owns the tree and does the moving. The phone keeps only where you look and what you wrote there. When a send is refused, or the chat does not go on, you are back at that place with everything you chose.

## Many files

A tap on the files line opens them, folded by folder, with a search. A tap on a file shows its changes. Here are 1,200 files:

![1,200 files in the sheet](https://land-feed.caketroll.cloud/m/SolenesInc/attn/58d9c9a9f779de52356757fc53305aa57dfbba5a28b71d1e775717fe749d8b8b.png)

## When a branch cannot go on

Some branches can only be read, for example one that another agent program ran. The panel gives the reason in place of the message field, and changes by itself when you switch the chat back.

![A branch that cannot go on](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ba02ee7f3755b26ff51f23c45100a52521e01a87e048cfc8afdd55e47999ae6a.png)

## What it replaces

Before, going back folded the later messages into a card with a "Bring back" button. That card is gone from the phone, because every branch is now in reach in the tree.

One gap: Antigravity cannot write summaries, but its chats still offer Summarize. A tap then says that no summary comes, and you can send without one.
