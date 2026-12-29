In the asks view, "Send" now always says "Send and stop" when sending will stop a command that still runs.

An agent's question can come with a command to try first. You press "Run", the command runs in a terminal beside the question, and sending your answer ends it. The button says so beforehand. Sometimes it did not: the command was running, the button read "Send", and sending stopped the command without a word.

This is the moment it went wrong. The command runs on the right, and the button at the bottom promises nothing:

![Before: a command runs beside the question, and the button reads Send](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c382ba3712b0c56e99786b7c79ebbad59c6368c752d6e636a514139851fda204.png)

The same moment now:

![After: the button reads Send and stop](https://land-feed.caketroll.cloud/m/SolenesInc/attn/17a37ecf293f34a4fdad87336f411009c32653b78b4c0c3f5edb2fd2384f745c.png)

The app draws the button again when a terminal's output shows that a command has started or ended. But when a terminal opens, the app first receives a copy of what the terminal already holds. If the command had started before that copy was made, the app knew that it ran, yet nothing told the button.

```mermaid
sequenceDiagram
    participant You
    participant App
    participant Terminal
    You->>App: press Run
    App->>Terminal: open and start the command
    Terminal->>Terminal: the command starts
    App->>Terminal: show me the screen
    Terminal-->>App: a copy, with the command running
    Note over App: before: the button keeps reading Send
    Note over App: now: the button is drawn again and reads Send and stop
```

Taking over such a copy now asks for the same drawing as output does. So does dropping one, which happens when the app opens a terminal again after its command has ended.

It was a matter of timing. In the same 30 tries on a busy machine, the button was wrong 2 times before and never now. The terminal's tab beside the question marks a running command from the same knowledge, so it is right in the same cases.
