A chat no longer fills the disk while its agent works on its own for a long time.

Each chat has a database file, and SQLite first writes every change to a log beside it (the `-wal` file). From time to time attn moves the log's content into the database, and SQLite then writes the log again from its start. Only a message or an approval from a person set that off. What the agent said went into the log and stayed there, so a long run without either made the log grow with every tool call.

Now the agent's own writes set it off too, by the same rule. At 1,000 pages (about 4 MB) attn moves the content in the background. At 4,000 pages the chat's next step waits until the disk has caught up, so the log cannot run away from it.

The size of the log in a run of 60 tool calls with a stand-in agent, one run each:

| | after 20 calls | after 40 | after 60 | when the run ended |
|---|---|---|---|---|
| Before this change | 7.8 MB | 16.5 MB | 24.1 MB | 24.8 MB, and growing |
| Now | 9.8 MB | 14.4 MB | 16.5 MB | 16.5 MB |

The log keeps its largest size until the chat's database closes, 10 minutes after the chat was last used. That is as it was.
