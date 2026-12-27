A chat whose agent attn cannot follow any more now stops with a failed run that names the error. Before, it tried again every second without end: the session showed work for hours, and nobody was told that anything was wrong.

attn follows an agent by reading what it wrote and storing that in the chat's log. When one of these steps fails, attn waits a second and tries the step again. That helps with a short hiccup, but some errors come back every time, such as a line that attn cannot read, or words that the log refuses. attn now counts the tries. After five in a row with nothing new in the log, it ends the agent and shows the run as failed, for example:

```
attn stopped attnx because the chat kept failing: chat: bad journal line "…"
```

Messages that were waiting stay in the chat. Nothing more happens by itself: the next message starts a new agent, which gets that message and the ones that waited. It does not get the failed message again, and does not go on with the failed run.

One case is different. When the log's database itself fails, there is no place to store the failure. attn then stops at the first error, tells the session that the run failed, and keeps the agent. The next message or command makes one new try with the same agent, so a chat never has two.

```mermaid
stateDiagram-v2
  [*] --> Following
  Following --> Waiting: an error
  Waiting --> Following: after 1 s
  Waiting --> Ended: 5 in a row, nothing new in the log
  Following --> Paused: the database fails
  Paused --> Following: a message or a command
  Ended --> [*]: run shown as failed
  Ended --> Following: next message, new agent
```

The limit of five comes from the daemon logs of two machines: in 67 runs no chat was cut off even once, so a healthy chat stays far below it.

This is an interim fix. The loop is planned to be replaced, and the wording of the failure will change with the work that gives all chat errors one form.
