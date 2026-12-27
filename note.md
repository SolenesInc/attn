# Going back in a chat no longer loses pictures or waiting messages

Two faults in going back in a chat are fixed. Going back is still behind the setting `chat_go_back_enabled`, which is off by default.

- **Pictures:** if you chose a message to go back to and then stashed what was in the composer, attn deleted every picture the composer held. That included the picture of the message still in the chat, and the pictures of the draft you had before. Now only the pictures that belong to the stashed words go.
- **Waiting messages:** if you had queued a message while the agent worked and then went back, or pressed Bring back, the queued message was gone. It now returns to the composer, as it does after a Stop.

The second one slipped past its test because the test's data left out the author that the daemon sends with each message. The test now has it.

Both were tried with a real Claude Code on Linux.
