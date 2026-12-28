When you close a bot's worker, its question goes away with it, and the bot learns that you closed it.

A bot can hand work to a worker, which is an agent of its own. A worker with a question asks its bot first, and the bot can pass the question to you as a card. Until now, closing the worker left that card behind. You could still answer it, but nobody was there to act on the answer. The bot also did not learn that its worker was gone.

What happens now depends on who closes the worker:

| Who closes it | The open question | What the bot hears |
|---|---|---|
| You, with the work unfinished | It is taken back, also when it is already a card | That you closed the worker |
| You, after the work was finished | It is taken back | Nothing, because it has the result |
| You, by removing the bot | It is taken back | Nothing, because the bot is gone |
| attn, or the worker itself to wait | It stays, and your answer brings the worker back | Nothing |

An answer that you gave before you closed the worker still counts and reaches the bot.

A closed worker can come back when its bot writes to it. It then reads that its question closed with it, so it does not wait for an answer that cannot come.

Deleting a worktree closes the workers in it. attn used to count that as your doing even when an agent deleted the worktree. It now records who did it, so your card stays when an agent cleans up.

If attn itself crashes in the middle of a close, the bot can miss the message about it.
