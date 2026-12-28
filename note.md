# A message to a worker that is closing reaches the worker

A bot could write to its worker while the worker was closing. The program that was about to end took the ring, the bot heard "notified", and the worker then closed and stayed closed. Nobody read the message.

A close first tells the machine and then closes the session's record. Between the two, a delivery saw an open session. Now a close announces itself until the record is closed, and a delivery waits for it:

```mermaid
sequenceDiagram
    participant U as User
    participant A as attn
    participant B as Bot
    U->>A: close the worker
    B->>A: agent_msg to the worker
    Note over A: the message waits for the close
    A->>A: the record is closed
    A->>B: "reopened session …"
    A->>A: the worker starts again in its conversation and reads the message
```

`TestAClosedWorkerOnAnOutpostComesBackThereForItsBotsMessage` failed on main for another reason: the worker was already open again and had taken the message, so "notified" was the right answer. The test now checks only what it promises. Tests with pause points check the answer in each order, at home and on an outpost.

What a message meets when the close does not go as planned:

| Case | What happens |
|---|---|
| The close fails or is given up | The announcement goes with the close's lease, on every way out, and the message rings the session that stayed open |
| Two that wait for each other | No close delivers mail while it has the session. A delivery that finds a close after it got the doorbell gives the doorbell back before it waits |
| The program does not end when asked | The message waits for the record, not for the program. Opening the worker again waits for the program's end, as before; one request to end it has a limit of 15 s |
| The outpost goes away during the close | The close is refused, and the bot hears that the worker waits for the outpost. When the connection breaks, that is at once; when it falls silent, the bridge gives up after 1 minute. The message rings the worker, which still runs, when the outpost is back |
| attn stops during the close | The restart finishes the close as attn's own, so the message opens the worker again |
| The session is no bot's worker | The address is read again after the close, so the sender gets the answer for a closed session |
| The message was sent before the user closed the worker | It stays unread, and the bot hears that the recipient is gone |
