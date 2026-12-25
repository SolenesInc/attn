# A bot's chat on the phone shows the messages the computer shows

The phone folded all but the last text of every turn under one "Worked for" line. In a bot's chat that hid messages the computer showed. Now the phone draws a bot's chat from the daemon's rows, in their order. Other agents' chats keep the phone's own fold.

| The daemon's rows for one turn | Phone before | Phone now |
|---|---|---|
| text, work, text (`all`) | one fold, one message | message, work row, message |
| work with a folded text, text (`last`) | one fold, then a second fold inside it | one work row, one message |
| work with no call, text | a fold around a line with no words | "Worked for 3s", one message |

The first turn ran under `all`: its two messages stand around the work row. The second ran under `last`: its first text is inside the row.

![A bot's chat on an iPhone: a turn with two messages around its work row, then a turn with one message](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2e9d6e96f3bedb0ef092607b5b7c5c99bd89f9afcecbe0a728f8a54481e27570.png)

A turn with no call shows its time, and its row opens to the text the bot folded away.

![The same chat with the row "Worked for 3s" opened to its text](https://land-feed.caketroll.cloud/m/SolenesInc/attn/53b34f6b273ef2f4000e81c2641b3547ea5404de9327cea0d89c1c088c708ed2.png)

A text can leave an open work row when its turn ends, as the answer of a `sent` turn that sent nothing does. The phone draws it once, also before it has read the row again. A reviewer found that it was drawn twice, which emptied the list.

The second commit repairs the iOS build. Since the move to the Rune fork (febf690c5b) it did not link, because the phone app did not name the framework PhotosUI.

Checked on an iOS Simulator paired with a scratch instance, with a stand-in agent.
