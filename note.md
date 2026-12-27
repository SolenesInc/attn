# An agent that waits for its own command keeps its state when attn restarts

An agent can finish its turn and leave a command running, such as a deploy or a
dev server. attn then shows it as parked, idle or waiting for you, and types a
message to it at once.

After a restart of attn's daemon, such an agent showed as working in a turn,
because Claude's screen says "1 shell still running" and attn had forgotten that
the turn was over. Messages to a parked agent then waited until the agent
started a turn by itself. This happened to two of two parked agents when the
last build was installed. An agent that had asked you something could lose its
"waiting for you" the same way.

attn already stores the commands that a turn left running, when it last judged a
reply and when the last request went out. When it starts, it now reads them
together:

| Stored facts | What attn shows |
| --- | --- |
| A command runs, and the reply was judged after the last request | the state from before the restart: parked, idle or waiting |
| A command runs, and a request came after that reply | working, because a new turn runs |

Nothing new is stored.
