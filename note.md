Sessions waiting on unanswered asks now stay open in the sessions list until every ask is answered or snoozed, and parents watching stopped child chains no longer get auto-quieted forever.

### Unanswered asks keep and reopen turns

Previously, answering one of two open asks closed the session's turn (both through hand-back and through queue-mode's quiet-notification auto-settle once the agent started handling the first answer), and settling a turn while an ask remained open left the session permanently closed because `ask_open` only matched asks created after the last settle.

Now:

- Answering an ask, following up on one, or sending artifact or surface feedback skips hand-back whenever the session still holds another open ask awaiting an answer, and marks the delivered inbox ring with `keep_turn` so queue mode does not auto-settle the turn on either local or outpost monitors while the agent runs.
- Open-ask checks follow current ask ownership (the session holding the ask's address, including after seed handover or crew succession) and ignore fire-and-forget tells that need no answer.
- Settling a turn without snoozing while an unanswered ask remains arms the 15-minute attention stop timer so the turn reopens if the ask is still unanswered. Across restarts, the stop wait is measured from the later of the stop or settle time, and `ask_open` is not suppressed by a previous judgment of that stop. Snoozing still suppresses reopening until the snooze expires.

### Flagging stopped watched child chains

Before this change, `wake_registered` auto-quieted a parent whenever any watched seed's tender or reporting delegate was merely live, even if the entire subtree had been stopped for hours.

The supervisor now distinguishes live from active progress:

```mermaid
flowchart LR
    P["Parent (idle)"] -->|watches| O["Orchestrator (idle)"]
    O -->|delegates| B["Builder"]
    B -->|working / wait / PR / snooze| Q["Parent & Orchestrator stay QUIET"]
    B -->|stopped with nothing moving it| F["Watched tenders active = false<br/>fall out of wake_registered and re-check parents"]
```

- A watched-seed tender or reporting delegate counts as active only when it is actively running (`working`, `launching`, `scheduled`, `recoverable`) or transitively holds an active wake (a working child, seed wait, open pull request, snooze, or scheduled automation), with cycle protection so mutual watches do not silence each other.
- When a resting child finishes a non-`wake_registered` checkpoint without notifying a dispatcher, settles its turn with no open ask, or stops for 15 minutes as an unwatched crew session, quiet watchers whose judged subjects reference it are re-checked. Across restarts, a prior `wake_registered` quiet verdict no longer suppresses re-checking once the wake stops holding.
- Bystander agents parked on another agent's ask stay quiet by design so one decision opens at most the asking session's turn.
