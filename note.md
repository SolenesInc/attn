One of attn's tests no longer hangs for 20 minutes now and then.

The test checks what happens when a bot sends a message while it works by itself, with no request from the user open. A stand-in agent plays the bot, and the test tells it when to start that work and when to end it. Both signals went through one named pipe, which the agent opened for reading twice. If the test was slow to close the pipe after the first signal, the agent's second open paired with it too. The agent then ran on, and the test's second signal waited for a reader that never came.

Start and end now have a pipe each, so one signal cannot count as both. Only the test and the stand-in agent changed.
