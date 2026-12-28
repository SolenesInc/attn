# Wait for the answer to a settle before a test cuts the outpost's link

Two tests of outpost agents could fail when the machine was busy. Each settles an
agent's turn and later disconnects the outpost, but waited only until the app saw
the turn settled. The outpost's own answer can come after that. If the link was cut
first, the home reported the lost answer as an error, and the test stopped there.

Both tests now wait for the answer too. Nothing changes in the product: a home that
loses the answer cannot know whether the outpost took the command, so it still
reports the failure.

```mermaid
sequenceDiagram
    participant App as Test's app
    participant Home
    participant Outpost
    App->>Home: settle_turn
    Home->>Outpost: settle
    Outpost-->>Home: the turn is settled
    Home-->>App: session update
    Note over App,Outpost: the tests cut the link here
    Outpost-->>Home: answer to the settle
    Home-->>App: command_outcome ok
    Note over App,Outpost: they now cut it here
```
