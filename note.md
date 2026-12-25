After a restart, an agent whose terminal answered late is found again without another restart.

When attn restarts, for example after an update, the agents' terminals keep running in a separate program, the terminal host. The new attn asks the host three times within a few seconds for the terminals it has. On a busy machine the host can answer just after the third try. attn then checked each session, saw that its terminal was alive, and stopped looking. Opening the agent in the app connected it again. An agent that nobody opened stayed cut off: when it ended, it stayed in the sidebar as if it still ran, until the next restart.

```mermaid
flowchart LR
  A[attn starts] --> B{host answers in 3 tries?}
  B -- yes --> C[terminals connected]
  B -- no --> D{terminal alive?}
  D -- no or unknown --> E[try again in the background]
  D -- "yes, before" --> F[left cut off]
  D -- "yes, now" --> E
  E --> C
```

attn already tries again in the background for every session it could not settle, at once and then up to two more times, 10 seconds apart. A session whose terminal is alive but not connected now counts as one of those.
