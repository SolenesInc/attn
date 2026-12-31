An agent's session can now have a parent in two ways: another agent delegated to
it, or a harness's own server started it. attn follows both in one chain. An
agent that a bot's worker started now counts as that bot's worker too, with the
bot's rules, and closing or grouping agents reads the same family everywhere.

```mermaid
flowchart TD
  bot[Bot's chat] -->|routine| worker[Worker]
  worker -->|delegated| builder[Builder]
  worker -->|started by the server| helper[Helper]
  builder -->|started by the server| helper2[Helper]
```

Before, attn followed only the solid delegation records, and the started
sessions kept their parent in a field that most readers did not look at. The
chain now takes the delegation first and otherwise the session that started it.
The parents of started sessions are read once and kept in memory until a session
row changes. On 5,000 session rows that read takes 0.7 ms.

A chat that an agent started also keeps its log for 30 days after it closes, as
a bot's chat already does, so you can open it again and read what it did.

Two faults of started chats are gone. attn dropped every state they reported, so
one looked as if it were still launching while it worked, and its times were
empty. A chat you open yourself gets a run when it launches, and attn accepts
states only for that run. A started chat never launches, so attn now gives it its
run as it opens the session, on the machine where the chat lives.

Nothing starts such chats for people yet. This is the groundwork for the attnx
server that all chats of a profile will share, which comes next.
