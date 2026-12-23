# Two fixes that attnx wrote

These are the first changes to attn that attnx, attn's own coding agent, wrote. It ran in an attn chat on GPT-6.3 Astra, and a reviewer's findings went back to it.

- **Reload restarts a chat.** "Reload this agent" and `attn agent reload` said that they worked on a chat, but the same process went on. Now a reload starts a new process on the saved conversation, and ends a run, a background command and a waiting approval, as the guide says. Tried live with attnx: a reload in the middle of a command killed the command, ended the run as interrupted, and the chat kept its memory.
- **A moved tile keeps what it had.** When a tile moved to another desktop, an app could get the new layout without being told where the tile came from, and forget what the tile had on screen. Each app now gets all moves since its last layout, also when one tile moves twice.
