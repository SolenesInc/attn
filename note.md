With `chat_approvals_enabled` on (still off by default), a chat call that waits on the user is drawn as a card at its row. The card says why the agent's mode asked, when Claude Code gives a reason.
- ⏎ allows the call once, Esc refuses it, and R refuses it with a reason.
- Tab moves between waiting cards.
- A message typed while a call waits refuses the selected call, with the message as its reason.
- A subagent's waiting call opens its parent row, and an answered row says what was chosen.

The protocol gains `ChatCallRow.waiting` and `ChatCallApproval.reason`. While a call waits, the chat stops its once-a-second clock, so the app draws nothing.

![Two calls waiting](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2122a2513fa0f7a32315c7e0ed861b764ff8b12f3ae11b0d0cc63816a050a00a.png)
![A refused call with the user's words](https://land-feed.caketroll.cloud/m/SolenesInc/attn/df95af327e2b78f58bf8b9783ec6a8d5358e8dc6f8e4a930512956cc76df33f5.png)
