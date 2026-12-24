When a chat's agent does not start, the chat now says so on a card, with the button that tries again. Before, a failed start and a failed run both ended on the same orange line, and the only way on was the composer's play button.

Two messages to a bot that did not start. Look at the second card: only the newest one has Retry.

![Two failed starts in a bot's chat](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ee0428bd1901d6bca4491f2a866412b04584c272a4859fc8ea71bf9c6e1d271c.png)

The card names who did not start, the step that failed, and the error as it came. In a bot's chat it names the bot; in any other chat it names the harness, such as "Codex did not start". A run that fails after its agent started gets the same card without a step:

![A run that failed after it started](https://land-feed.caketroll.cloud/m/SolenesInc/attn/592e7fdc9edda0b0df751a1653d21096e5f02996609f585c392c93ccac87bdbd.png)

Retry, or Ctrl+Enter (Command+Return on a Mac), sends the message again. A run that the person stopped, and one that reached a usage limit, keep their one line.

Which one a chat shows depends on how the run ended:

```mermaid
flowchart TD
  E[A run ends without an answer] --> S{Stopped, or at a usage limit?}
  S -- yes --> L[One orange line]
  S -- no --> N{Did the agent start?}
  N -- no --> A["Card: name did not start, failed step, error"]
  N -- yes --> F["Card: The run failed, error"]
  A --> R[Retry, on the newest card while the chat can continue]
  F --> R
```

The chat's log now records "did not start" as a fact of its own, beside the reason. So a Codex chat that is signed out says both: its agent did not start, and it needs a sign-in. The log also keeps which harness failed, so an old card keeps its name after the chat moves to another harness.

The phone keeps one line, "Codex did not start: ..." with the error. Runs that failed before this change read "The run failed" with their old sentence.
