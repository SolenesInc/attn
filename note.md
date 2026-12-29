# Unread messages are no longer sent along with the next one

This reverts a94f612c94, which turned `main` red: seven tests in `internal/daemon` failed. They were right, and the change was wrong in two cases:

- **You reword a failed message and send it again.** The agent did the old version first, and then the new one.
- **Another bot's message was the unread one.** It went out ahead of the person's words, although the bots already have their own way to hand it over again.

For example, "another way" fails because the agent cannot start, and you send "another way, again":

| | What the agent reads |
|---|---|
| With a94f612c94 | "another way", then "another way, again" |
| Now, as before it | "another way, again" |

A message that no agent read still ends in a failure that says so. Send it again to have the agent do it.

The other half of that landing stays: the provider keeps its name in the composer, and the phone offers **Continue** only after a run that you stopped.
