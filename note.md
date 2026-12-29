# The test that closes a worker before its first turn now closes it before its first turn

One test on main failed now and then: the one where you close a bot's worker before that worker has begun its first turn. Nothing in the product changed.

The test waited for the stand-in agent to launch and then closed the worker. The stand-in sends its first prompt right after it launches, so on a slow machine the turn began before the close took effect. Attn then records the delegation as completed, because the worker did start, while the test expected it to have failed.

The stand-in agent now stays held while it boots until the close is over, so the turn cannot begin first. What the test expects is the same: the delegation fails, and the bot hears only that you closed its worker.
