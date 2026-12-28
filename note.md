# A bot's routine waits for the worker of its last run

A run of a routine now lasts until the work it handed out is over, not only
until its own turn ends. Before, a routine that starts an agent every morning
could start a second one while the first still worked.

When a time comes too early, the routine skips it and says so. The run that
still works shows the working dot.

![One skipped time above the run that still works](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b5a90e21f300406e2e0cc61168fbce7e0e3599244f79bcaa2564daad54889e9a.png)

Several skipped times in a row take one line.

![Three skipped times in one line](https://land-feed.caketroll.cloud/m/SolenesInc/attn/352e4b88f419006cf1a3aa3e04631cdcb9aee0edb0df040acd32307f0aa4fd8e.png)

- An agent that waits for a date or a message does not hold up the next run.
- `attn routine show` prints the same lines.
- When you remove a routine, no new run starts, and its agent finishes. The
  routine's chat stays until then, so the result still reaches your bot.

# A worker hears when you close one of its own workers

When you close a worker before it is finished, attn now tells the agent that
started it, and nobody else. Before, attn told the bot, also when another worker
had started it, and that worker went on waiting.

- A worker that waits with its session closed wakes for it.
- When the worker that started it is closed for good, attn tells nobody.

# A bot reads the title of its worker's question

The bot now sees the title that the worker gave its question, above the
question itself.
