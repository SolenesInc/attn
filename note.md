A phone app that reads Home Gateway api 37 can now find out what a message is talking about. The home tells it which chat belongs to a bot, and answers two questions about things the phone does not hold. Nothing looks different yet. The phone app will use this to draw a mark before each seed, agent and bot that a message mentions.

A phone holds the open seeds, the seeds closed in the last day, and the live sessions. A message can name older things: a seed harvested last month, or an agent that has closed. Until now the phone could not tell such a thing from one that never existed.

```mermaid
sequenceDiagram
    participant P as Phone (paired with Personal)
    participant H as Home
    H->>P: sessions: a bot's chat carries bot = b-4m2k8p
    Note over P: a message names a seed and an agent the phone lacks
    P->>H: seed_lookup, ids: [s-7k3f9m, s-of-another-profile]
    H->>P: seed_lookup_result, seeds: [s-7k3f9m, harvested]
    P->>H: sessions_closed, ids: [a closed agent, an unknown id]
    H->>P: sessions_closed_result, closed: [the closed agent]
```

An id that belongs to another profile gets the same answer as an id that names nothing: it is left out. So a phone never learns that the thing exists elsewhere. One seed lookup takes 200 ids at most, as the desktop's does, and both now run the same code. Session ids must be whole; a short id names nothing here.

Phones on an older api see no change.
