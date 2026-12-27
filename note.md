The tests that kill the chat daemon in the middle of its work now kill it at the moment they mean to, and no longer fail by chance on a busy machine.

attn tests its chats with recorded plays: a stand-in agent, a real chat log, and a daemon that the play kills at a chosen point to see what the next daemon makes of it. One of them failed on `main` today. It looked as if a message had been lost. It had not: the play killed the daemon before the daemon had stored the message or told its sender that it had it.

The cause is one more round. After the chat writes something down, its loop goes round once more to see whether anything is left to do. That last round passes the same point at which the play kills the daemon. The play used to let it go by with a wait of 160 ms in which nothing happened. When the machine was slow, the round came later and used up the kill meant for the next step.

```mermaid
sequenceDiagram
    participant P as Play
    participant L as Chat loop
    P->>L: step 65: the agent writes
    L->>L: store it
    Note over P: before: wait 160 ms, go on
    P->>L: step 66: a message for the agent
    L-->>P: last round of step 65, late
    P-xL: kill, before the message is stored
```

The loop now says when it has nothing left to do, and the play waits for that before it goes on. The point it says this at exists only for tests, as the kill points do, and does nothing in an attn that people run. When the loop has failed and waits a second for its next try, that counts as nothing left to do too, because a play's clock stands still until the play moves it.

The plays also got faster, since no step waits for silence any more: the one that failed takes 5 s instead of 28 s.
