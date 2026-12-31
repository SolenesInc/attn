# See how much of your weekly Claude limit is used

A Claude Code chat now shows, beside its context meter, how much of the plan's weekly limit is used and when it resets: `7d 4%, resets in 6d 17h`. It turns yellow from 70% and red from 90%. The phone shows it under the chat's title, and a narrow chat on the Mac leaves out the reset. An unknown number shows nothing.

attn asks Claude Code's `get_usage` when a chat opens or a turn ends, at most every five minutes over all chats and never on a timer. All Claude chats on a machine share the answer, and it survives a restart.

- **Only Claude Code fills `ChatState.weeklyLimit`.** Approved as a single-implementer field, and `docs/internal/harness-contract.md` lists it.
- **The SDK marks `get_usage` as experimental.** If its shape changes, the number goes stale or disappears, and chats keep working.
- **The recorded Claude plays changed** because they now hold the extra request.

![Mac](https://land-feed.caketroll.cloud/m/SolenesInc/attn/414758d2c5dfa6397523f11b152788c42f22bf1c097b5a56cbf9e56dbb3b5aff.png)
![Narrow chat on the Mac](https://land-feed.caketroll.cloud/m/SolenesInc/attn/876350bf680ac598415d88573e846f46a1720e438d06d96c32a24892f1992695.png)
![iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1e9692a5ff3b277cdf48785041b07474944aee0cda4474b6a089e10aed9fbb4c.png)
