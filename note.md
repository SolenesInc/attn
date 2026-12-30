attn behaves as before. This repairs two tests that could hang on a busy machine.

When a launch fails, attn owes you a turn: the agent shows up as waiting for you. Pressing retry settles that turn before anything else runs. Once the agent has started, it rests at its empty prompt and opens a new turn, as every new agent does.

```mermaid
sequenceDiagram
    participant App
    participant attn
    participant Agent
    App->>attn: retry the launch
    attn->>App: the failed launch's turn is settled
    Note over App,attn: the tests now look here
    attn->>Agent: start
    par in either order
        attn->>App: the launch is over
    and
        Agent->>App: idle at the prompt, a new turn is owed
    end
```

The tests looked for "the launch is over and no turn is owed". That was true only when the end of the launch reached the app before the agent came to rest. In the other order the app never saw it, and the test waited until its guard ended it. They now hold the retry at its first step, before any agent runs, and read the turn there.
