The app now does about half the work it did each time an agent starts or ends a turn, when a profile holds thousands of sessions. Nothing looks or behaves differently.

On each such change the app builds its sidebar again. For every agent row that nobody dispatched, it read every session, and the garden's waiting seeds, to learn whether that agent has a delegate, which decides whether the row wears the delegation mark. For every desktop, it read every session again to find the agents on it. So the cost was rows times sessions, plus desktops times sessions.

```mermaid
flowchart LR
  subgraph Before
    R1[each row] --> S1[all sessions and waiting seeds]
    D1[each desktop] --> S2[all sessions]
  end
  subgraph After
    S3[all sessions and waiting seeds, read once] --> M[who has a delegate] --> R2[every row]
    S4[all sessions, read once] --> G[agents by desktop] --> D2[every desktop]
  end
```

The list of who has a delegate is made only when a row needs it: an agent that was itself dispatched always wears the mark. The headers of a desktop's tiles use the same list, so a desktop that shows only delegates never reads the sessions for it. Nothing is kept between builds.

CPU of the main thread for one simulated turn, with 10,000 seeds, 72 asks and 12 desktops of 4 agents, all made up. Each number is the median of four back-to-back pairs of runs of 20 turns, in a release build:

| Sidebar | Sessions | Before | After |
|---|---|---|---|
| Desktops | 9,000 | 119 ms | 60 ms |
| Desktops | 60 | 38 ms | 26 ms |
| Queue | 9,000 | 125 ms | 62 ms |
| Queue | 60 | 19 ms | 17 ms |

Most of what remains is elsewhere: laying out and drawing the frame, and freeing the old copy of the sessions.
