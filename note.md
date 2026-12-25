# Finding the agent an ask belongs to no longer slows attn down as sessions and seeds pile up

Each time an agent's state changes, attn works out which agent every ask belongs to. On an install with thousands of sessions and seeds that could freeze the app: a development build showed no window four minutes after launch.

An ask about a seed belongs to whoever tends the seed now. To find that agent, attn went through every session, and for each session it searched the whole garden for the same seed again. Sorting the list repeated all of that for each comparison.

Now attn reads the garden once for the seeds of all asks, then the sessions once for their agents. Each pass stops when it has found everything it needs. The sidebar and the desktop chips share one look at the open asks instead of one per row.

```mermaid
flowchart LR
  subgraph Before
    A1[each ask] --> S1[each session] --> G1[search the whole garden]
  end
  subgraph After
    A2[all asks] --> G2[one pass over the garden] --> S2[one pass over the sessions] --> L2[the list, sorted once]
  end
```

CPU time to build the list of asks once, with 9,000 sessions, 10,000 seeds and 72 asks made up for the test (release build, medians):

| Asks | Before | After |
| --- | --- | --- |
| 72 open, their seeds spread over the garden | 682 s | 4.1 ms |
| 12 open, their seeds among the newest 300 | 501 ms | 0.76 ms |

A whole simulated turn of one agent at that size went from 889 ms to 132 ms. Most of what is left is not about asks: the largest part is the delegation mark on each sidebar row, which this change does not touch.

Every ask keeps the agent and the place in the list it had. The old and new code gave the same answers on 900 made-up asks.
