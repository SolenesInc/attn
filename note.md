When an agent presses something in a module's tile that you popped out into its own window, what the press leads to in the main window now stays the agent's. It can no longer settle an agent's turn, close an agent or start a crew member as if you had pressed.

attn marks each input an agent sends with the id of its request. A module's screen may run attn's person-only commands only for input that has no such mark. A tile in its own window cannot act on the main window directly, so it hands the work over, and the main window runs it a moment later. The mark stayed behind, so the main window took the work for yours.

One case: an agent presses "All agents" in a popped-out tile, and your sidebar is a module's screen that answers that action by settling a turn.

```mermaid
sequenceDiagram
    participant A as Agent
    participant T as Tile's own window
    participant M as Main window
    participant S as Sidebar's screen
    A->>T: press, marked as the agent's
    T->>M: run "All agents", now with the mark
    M->>S: action, as the agent
    S->>M: settle the turn
    M-->>S: refused, only you may
```

Before, the mark was missing from the second step, and the last step settled the turn. The mark is now taken along at the one place where all work for the main window is handed over, so each kind of work keeps it. Your own press in the same tile works as before. A tile that is not popped out already behaved correctly.
