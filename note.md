# A failed start folds to one line once the agent works again

When an agent could not start, its chat showed a large card, "Scribe did not start", and the card stayed there for good. Now the card folds to one line as soon as a later start works, whether you pressed Retry or sent another message. Every earlier card of a failed start in that chat folds with it.

Here Scribe failed to start twice, and then Retry worked and it answered:

![Two folded lines in a chat with an answer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4e1aa865a406d6182db0ffc9624c835ed2d3dbc9eefd02aacc44eb14c7e11346.png)

Press a line, or reach it with Tab and press Space, to read the error again:

![The first line unfolded to its error](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b93949d4120f6d2957de3bb3ffc04eec6e6c64ee0163afb6038c954f5f8fdd74.png)

A new bot also gets its opening line back. Before, a bot whose first start failed never showed "Tell Quill what it is for." Now it does once Retry works, until you send the first message:

![A new bot after a Retry that worked](https://land-feed.caketroll.cloud/m/SolenesInc/attn/92f27f108db08d48b9c238935b40e49005b025e2c7420adf6ed663d5cffed471.png)

While no start has worked, every card stays whole. A run that failed after it started keeps its card, "The run failed".

## How the app knows that a start worked

The app stores nothing new. It reads the rows of the chat, so the lines are still lines after a restart. Anything the agent made proves that it started.

The row "Ana continued", which Retry leaves in the chat, needs more care, because attn writes it at two different moments:

```mermaid
flowchart TD
  R[Retry] --> W{Does a message wait for the agent?}
  W -- no, as in a new bot --> S1[Start the agent] --> N1["Write 'continued'"] --> F[Earlier cards fold]
  W -- yes --> N2["Write 'continued'"] --> S2[Start the agent] --> A[The agent answers] --> F
```

So the row counts as proof only while no message stands before it in the chat.

One case is left as it is. An agent can launch and then refuse its session, for example because it is signed out. In a bot with no message yet, the card then folds although the agent cannot work. The first message ends in its own card with the error.

## Making a bot from the command line

`attn bot new` now says what to do when the agent does not start:

```
did not start: attn cannot read its key for agent tools: permission denied
to try again: message the bot, or press Retry in its chat
```

In its JSON answer, the reason is now called `start_error`. It was `not_started`, a name that no release had.
