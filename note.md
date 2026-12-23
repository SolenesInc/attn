# Read a live chat on the phone

A chat session can open on the phone as a conversation instead of a terminal. Answers show with their work folded above them, the working turn is live, and earlier messages arrive as you scroll up. You can send while the agent is idle, copy a message, continue a stopped turn, read the queue and revoke an approval rule.

**Nothing changes for phone users yet.** The screen cannot answer a waiting call or stop a run, so builds leave chats off. Set `ATTN_PHONE_CHATS=1` to build with them. The next slices of s-6zapp9 add both and then turn chats on.

- The Home Gateway now sends each session's harness name (`agent_name`), so the phone keeps no list of its own.
- Opening a 996-entry, 4 MB chat receives 15 KB. A chat you leave stops sending.
- Known fault while chats are off: two approval marks on one screen blank it, for example two waiting chats in Queue. The next slice lands the fix and its test.
- Inline code has the approved rounded background on both platforms, drawn by a small native module (`attn-rounded-text`). It uses React Native's text effect API, which is marked unstable, so a React Native upgrade must check it.

![Scrolling, jumping and following on Android](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1b902a1d1645796ea0af1f03663e932cc1936a5de020d83c9751805bb1021c1b.mp4)
![The same on iOS](https://land-feed.caketroll.cloud/m/SolenesInc/attn/cf4f91f3c7ed26214d7d7c0dd28cc75d186248343a0844bafc78b6d8c315ae73.mp4)
![A chat on an outpost](https://land-feed.caketroll.cloud/m/SolenesInc/attn/63be34552ca8bc964a77d9c3940e13ab633fb7b90601ba1b94473d31f53366f7.png)
![Queue rows with a crew icon and a role mark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ec4514958241064a5827dded7c88a5cb15e88b66604243d7a9702467b20d0c51.png)
![Rounded inline code on Android](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ac0c53c3717e6ffe68798f6fafd4108ae572c75a0d682896a1e294df3ac440bd.png)
![Rounded inline code on iOS](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f3962a1beac8144ec41d51708a63a35aea2f013c8bb63e2449d7b6cc27e27644.png)
