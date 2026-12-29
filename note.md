# A failed chat says why it stopped and what you can do about it

When a chat's agent stops with an error, the chat now ends in a card. The card says what is wrong in one line, such as "Account is out of credit" or "Agent did not start", and has a button for each step that can help: sign in, connect, replace the key, choose another model, compact, install or retry. The raw error is under **Details**. Ctrl+Enter (⌘↩ on a Mac) takes the first step.

In this picture a run failed while one more message was waiting. The card stands where the run ended, the message shows as **Waiting**, and the agent's logo in the sidebar has the failed mark:

![A failed run with its card, a waiting message and the failed mark in the sidebar](https://land-feed.caketroll.cloud/m/SolenesInc/attn/074f25f510f48033f49345a77ebcd5f9b38bdbf1db19b6b3f4591bc9faec65c9.png)

When you scroll away from the card, a bar above the message field says the same and has the same buttons:

![The same failure as a bar above the message field](https://land-feed.caketroll.cloud/m/SolenesInc/attn/122b521912c78e19b4bba5ddbc4c32327b5436b7f0d414e4c1e567927bbcc552.png)

## What happens to waiting messages

A message that waits behind a failed run is not sent into the failure. It stays until you take a step or write something new.

- **Retry** goes on with the failed run first, and then sends what waited.
- **Compact** compacts first, and then sends what waited.
- **A new message** goes after the ones that already waited.

This also holds when you move the chat to another agent, and after attn restarts.

```mermaid
stateDiagram-v2
    Working --> Failed: the run ends with an error
    Failed --> Failed: attn restarts, or you choose another model
    Failed --> Working: Retry, Compact or a new message
    note right of Failed: your messages wait here
```

## Who decides that a chat has failed

The daemon decides, from the chat's log, and sends the kind of failure with the session. The card, the bar, the sidebar mark and the Failed group on Home all show that one answer. Before, a view could only guess it from the rows it had loaded.

A bot whose run failed has the failed mark in its row, beside the "?" when it also has an open question.

## Known limits

- If you compact while a message waits, that message goes out after the compaction, but the failed run itself does not go on.
- If the agent starts a run by itself after a failure, for example when a command it left running ends, the failure goes away but a waiting message stays until you write again. The fix is ready and lands next.
- After two starts in a row that failed, Retry sends only the newest message.
- The phone keeps its own wording and buttons for failures for now.
