# Queue v2 stays right while the app is closed

With the experimental Queue v2 on, you can now quit attn on the computer and trust the queue on your phone. Before, an agent that asked you something after you quit was missing from the phone's queue, although the phone had the ask. Opening attn again did not help: a working agent's ask was in no list there either. And when you answered from the phone, the agent could stay in the computer's queue with nothing left to settle.

attn's background process remembers which agent holds each open ask, so that it does not work that out again for every update. It refreshed that memory only while a computer app was connected, and a phone did not count as one.

```mermaid
sequenceDiagram
  participant A as Agent
  participant H as attn in the background
  participant P as Phone
  participant M as Computer app
  Note over M: closed
  A->>H: asks a question
  H->>H: what it remembers is now out of date
  H->>P: the agent needs you, for this ask
  P->>H: your answer
  H->>H: out of date again
  M->>H: opens
  H->>M: the queue as it is now
```

Now every change to an ask, or to who holds it, marks the memory as out of date, whether or not an app is connected. The next app or phone to be told makes attn read it again. attn also keeps a list of the agents whose asks changed in the meantime, so an app that connects between two changes still hears about the second one.

With Queue v2 off, nothing changes.
