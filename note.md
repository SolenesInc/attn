The phone's queue now gives its room to the agents that wait for you. Before, every closed or working agent above a waiting one took a row as tall as the one that waits, so a deep family pushed the work off the screen. This applies with Queue v2 on.

Before and after, light and dark, on Android. Look at the lower family: three closed agents and one idle agent stood above the one that waits, and now share one line.

![The queue before and after, light and dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2bae5e98093797f5ff621ec2cf3614219c9e2e1b35750983b2f9d15f89165328.png)

An agent that waits keeps a full row: its name, its open asks, how long it has waited and its role. An agent above it that does not wait is a thin grey line with a small circle. When several follow each other and each is the only one under the last, they share one line. That line names the nearest agent and counts the rest, such as "+3".

Press the line to open the run in place. Press any of its lines to close it again. The phone forgets which runs are open when the app restarts.

![A run of agents, closed and then opened](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e3c6eb981c5b343a628255331b845dc222d1981fbe0cf535179444f936a37492.png)

The run is worked out on the phone from the tree that home already sends:

```mermaid
flowchart LR
  A["tree of agents from home"] --> B{"does the agent wait?"}
  B -- yes --> C["full row"]
  B -- no --> D{"only one under it, also not waiting?"}
  D -- yes --> E["joins the run below it, +N"]
  D -- no --> F["thin line that ends the run"]
```

The computer's sidebar got the same tree in the landing just before this one, and both are judged by one shared list of cases, so they show the same rows.

A waiting row no longer names its role or its harness, because the icon at the right and the logo at the left say both. A second line appears only when it has something to say: that the agent needs approval or is offline, which computer it runs on, or that a pinned agent such as the Chief started it. Press the role icon to see the agent chain, which looks as it did.
