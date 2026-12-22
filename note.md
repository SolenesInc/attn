# Long attnx chats keep going

attnx, attn's own coding agent (a chat harness behind the experimental setting `attnx_chat_enabled`, off by default), now makes room when a conversation gets too long. It writes a summary that takes the place of the older part for the model. The chat keeps all of it for you, and shows one line where it happened:

> Compacted when full · 272k → 20k tokens

- **On request or by itself.** `/compact` in the chat box, the idle and close compactions, and a conversation that reaches 272,000 tokens all work as they do for the other chat harnesses.
- **Through crashes.** A compaction that attnx dies in goes on after a restart. If attnx cannot start again, the chat says why and takes the next message, where it used to stay "compacting".
- **Through a daemon that dies at a bad moment.** When attn itself was killed between the end of attnx and the start of the next one, the open run waited for your next message. attn now goes on with it at its next start. Where that start fails, as on an outpost whose home is not connected yet, the run still waits for the next message.
