# You can go back to the message after one that a bot sent on its own

A bot can send you a message while it is not working on anything of yours, for example when a build it started has finished. If you then wrote to the bot, your message had no **Go back to here** control. Now it has.

attn offers going back on a message when it knows where the Claude session stood right before it. It wrote that down at the end of each run, but a message that the bot sends on its own is not part of a run, so nothing was written down there. attn now looks past such a message to the run before it.

An example, with the bot's own message in the middle:

| The chat | Before | Now |
| --- | --- | --- |
| You: "first", and the answer | can go back | can go back |
| Bot, on its own: "The build is done." | | |
| You: "second" | no control | can go back |

When you go back to "second", the bot's message stays in the chat, and Claude goes on from the answer to "first".

Going back is still off by default, behind the setting `chat_go_back_enabled`.
