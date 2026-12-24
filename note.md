A bot's routine can fail before it begins, for example when its agent is missing. The bot's chat now shows that as one quiet line: a red mark, the routine's name, the time and "did not start".

![The folded line in the bot's chat](https://land-feed.caketroll.cloud/m/SolenesInc/attn/01bf0a00882d3d7342f1b81e40768b4bd26f09014dca25def6553f589f72ea5c.png)

Press the line, or reach it with Tab and press Space, and it opens in place. You see the whole error, and Run now under it. A second press closes it. If Run now is refused, the reason appears under the button.

![The line opened, with the error and Run now](https://land-feed.caketroll.cloud/m/SolenesInc/attn/23afeb47c759c8a171ecdc2426f5d4c17e767537febd7ab6457bb374569f94ae.png)

The bot's row in the sidebar keeps the last thing the bot said, instead of the failure. The bot still reads unread, and your phone still gets the message.

A run that began and failed later is a different case, because there is a conversation to look at. It keeps its line with Open run. attn tells the two apart by how the run first ended:

```mermaid
flowchart TD
  A[The routine's prompt is sent] --> B{How did it first end?}
  B -->|The agent never started| C[One line that unfolds: error and Run now]
  B -->|It began, then failed or lost its agent| D[Line with Open run]
  B -->|You stopped it| E[No line]
  E -->|You write later and the agent cannot start| D
```

If you open the routine's own chat after a failed start, its card now names the bot instead of the agent program.

People who write modules get two new parts: a box that shows an error as it came, and a way to tell screen readers whether a control is open or closed. The line closes again when it scrolls out of view, because attn does not remember which lines you opened.
