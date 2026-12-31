A phone can now ask which models a chat can use, and move the chat to one of them. No phone shows this yet: the button and the sheet that use it land next.

Until now a chat's model could only be changed on the computer. A phone user whose agent reached its weekly limit had to find a computer to go on.

The phone reads one agent at a time. The home answers with the agents installed on the chat's own machine, the state of the agent asked about (ready, or not signed in), and its models, grouped by who pays for them when there is more than one payer. A chat that runs on another computer gets that computer's models, not the home's.

The answer comes from the list the machine already stored, so it does not wait on an agent's program. When the user opens the models, the phone also asks for a renewed list, which shows at the next reading. A phone that only wants the name of the chat's model does not ask for one.

```mermaid
sequenceDiagram
  participant P as Phone
  participant H as Home
  participant M as Chat's machine
  P->>H: chat_models, for one agent
  H->>M: stored models, sign-in state
  M-->>H: models, limits, accounts
  H-->>P: chat_models_result
  H->>M: renew the stored list, when the phone asked
  P->>H: chat_model, with agent, model and effort
  H->>M: change the chat's model
  H-->>P: chat_result
```

Changing the model follows the same path as the computer's picker, so the same rules hold. While a reply runs, the running agent finishes it, and the next message goes to the new one. To change only the effort, the phone leaves the model empty, and the chat keeps the model it has.

A phone can only read and change chats of the profile it is paired with. Phones from before this change work as they did.
