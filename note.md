# An agent that waits for a seed always hears that it closed

An agent can close its session and ask attn to bring it back when another seed closes (`attn seed wait <seed> --seed-closes <other>`). In two short moments attn could miss the close. The agent then stayed closed until its deadline, hours later, and was told that the other seed "did not close".

- The other seed closed while the wait was still being checked and saved.
- attn stopped right after it saved the close and before it told anyone. `attn daemon stop` ends the daemon at once, so an update of attn could do this.

attn used to tell the waiting agent only at the moment of the close. It now also looks at the awaited seeds right after it saves a wait, and once when it starts.

```mermaid
sequenceDiagram
    participant A as Waiting agent
    participant D as attn
    participant B as Agent on the other seed
    A->>D: wait until s-b closes
    D->>D: s-b is still open
    B->>D: harvest s-b
    D->>D: no wait names s-b yet, so nobody is told
    D->>D: save the wait
    D->>D: look at s-b again (new)
    D->>A: s-b was harvested
```

The notice has the same id each time for one wait and one seed. An agent that was already told is not told again after a restart.
