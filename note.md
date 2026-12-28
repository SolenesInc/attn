When Claude Code cannot start a chat, attn now always says that the run failed.

attn starts a Claude program for each chat and hands it the words that wait. The program can exit before attn has read anything from it, or it can be too old for attn to use. In both cases attn put the words back in the chat, but it reported the turn as ended instead of failed, or did not report it at all.

A bot shows the difference. Say that you write "hello" to a bot and its Claude exits at once. Before, the bot could stay in its resting colour, and your phone stayed quiet. Now the bot turns to its waiting colour, and your phone gets the "did not start" notification that the other agents' chats already sent. An ordinary chat still goes to rest, as it did.

A start that you end yourself is not a failure. When you stop a bot's chat while its program is still starting, the bot goes back to rest and nothing rings.

Work that waits for a bot depends on this too. The coming change that sends a worker's question to its bot first needs to know that the bot could not start, so that it can pass the question on to you.
