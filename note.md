Going back to an earlier message in a chat now has recordings that say what attn does today. Before this, no recorded chat went back, so a change to how chats are stored could have altered it unnoticed. Nothing changes for users.

A play feeds a recorded or hand-written conversation to the real daemon code and compares each step with stored values: what the agent was started with and sent, what the chat log holds, and what the timeline shows. Five new plays go back:

| Play | What happens |
|---|---|
| Go back | The chat returns to its second message, then a new message follows |
| Go back twice | Two go-backs in a row, so the first ends up inside the turns that the second set aside |
| Go back during a run | attn stops the open run first, and withdraws the message that waited |
| Bring back | The turns return, and a second Bring back swaps the two sides again |
| Go back past a switch | Codex, then Pi, then Codex. The chat returns to a message from before the switch |

The last one also records two refusals. While Pi has the chat, it cannot go back to a message that Codex answered. After Codex went back, the turns cannot be brought back.

Each play also runs with a new daemon after every step. These plays compare the places a chat can go back to as well, which the older plays leave out.

Going back is due to become a tree of branches. The stored values will be recorded again then.
