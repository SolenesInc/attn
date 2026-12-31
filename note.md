Sending a message to an agent from a new, blank board opened with the phone's `+ New` button now works on the first tap instead of failing with a refusal. It also works when you tap Send right after drawing your first stroke while that board is still being saved.

A new board from the phone stays unsaved in memory until you add a stroke, add a page, or send a message about it. Picking an agent updates that unsaved record without writing it yet. Previously, pressing Send or Return waited on saving the board record before asking attn to send the agent message. Because waiting suspends the Lua press handler, attn dropped the person's press tag before `agent.message` ran, and the phone refused the send with `MESSAGE_NEEDS_A_PRESS` while leaving the message in the box.

The diagram below compares the previous send flow with the updated flow in the Board screen script.

```mermaid
sequenceDiagram
    participant Person
    participant Board as Board script (send)
    participant Home as Home store
    participant Phone as Phone host

    Note over Person,Phone: Before (press tag lost across yield)
    Person->>Board: Tap Send on unsaved + New board
    Board->>Home: store.put("boards", id, record) [yields, drops press tag]
    Home-->>Board: ok
    Board->>Phone: attn.run("agent.message", ...) [pressed = false]
    Phone-->>Board: Refused (MESSAGE_NEEDS_A_PRESS)

    Note over Person,Phone: After (write queued without yielding press handler)
    Person->>Board: Tap Send on unsaved + New board
    Board->>Home: task.spawn -> store.put("boards", id, record)
    Board->>Phone: attn.run("agent.message", ...) [pressed = true]
    Home-->>Board: ok (or retried with backoff if dropped while screenshot settled)
    Phone-->>Board: ok (board saved and message delivered)
```

Now the send handler starts saving the unsaved board inside `task.spawn` right before calling `attn.run("agent.message", ...)`. Because `task.spawn` runs up to its first yield immediately without suspending the press handler, the board write is queued ahead of the message while the press handler keeps the person's press tag for `agent.message`. If the initial board write fails over a momentary drop while the phone is still waiting for the keyboard to dismiss and taking the screenshot, and the message then succeeds after reconnect, the Board retries saving the board with exponential backoff (or surfaces a refusal) so items the agent draws on the board are never orphaned.
