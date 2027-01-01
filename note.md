With Queue v2 on, the computer's list of waiting agents is much shorter. Agents that wait for you keep a full row. The agents above them, which wait for nothing, shrink to thin lines.

Before, an agent that had closed long ago took as much room as the one that needed you, and every one of them moved the next a step to the right. A deep family pushed the work off the screen.

Below, the same made-up queue: before, now, and now with the line opened.

![Before, after, and the opened line](https://land-feed.caketroll.cloud/m/SolenesInc/attn/af49af14966c5cff3a87eb47f06b97291cd9e06c4821206537bd56948234c382.png)

When several resting agents follow each other, each the only one under the last, they share one line. It names the agent nearest to the one that waits, and "+3" means that it stands for three more. Pressing it, or Enter on it, opens them in place. Pressing any of them closes them again. A line for a single agent says its state, such as "closed", and opens that agent.

```mermaid
flowchart LR
  A[closed] --> B[closed] --> C[snoozed] --> D[waits for you]
  subgraph one thin line, +2
    A
    B
    C
  end
```

A fork or a waiting agent ends such a line, so the list never hides where work splits. An opened line stays open in that window until the app restarts. Fold still hides every thin line.

The sidebar, the Sessions module and its tile on Home all show this. The title bar's list stays flat. The agent chain, Cmd+K and the desktop list keep their rows, and their tree lines now join without gaps.

Modules can draw the same thin rows and joined lines, and can put a list's cursor on a row they name. The phone gets its own version in a later landing, judged by the same shared cases.
