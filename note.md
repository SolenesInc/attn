# Every home can send its delegations to another machine

You no longer turn on an experiment to choose where delegated work runs. As soon as a home has a second machine, the Machines tile shows **New delegations →** at its foot, and you choose there.

Nothing moves on its own. The default is `here`: a delegation starts on the machine of the agent that asked for it. One case is different: a home that saved another choice while the experiment was off starts to follow that choice now.

The menu at the foot of the Machines tile offers `here`, `auto` (the least busy machine), each machine, and each group of machines:

![The routing menu in the Machines tile](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f4e39bc7f3d4479396553f593553e1ef2041c21fb76901f2f644be31d97d25f1.png)

## A choice never points at a machine that is gone

Before, you could remove a machine while work was still being sent to it. The saved choice then named nothing, and the next delegation was refused. Now attn clears such a choice at the moment the machine goes, for the home and for each agent.

```mermaid
flowchart LR
  A["You remove build-box"] --> B["Settings says that new delegations go there, and asks"]
  B -->|Remove anyway| C["In one step: build-box goes, and every choice that names it is cleared"]
  C --> D["The home goes back to here"]
  C --> E["An agent follows the agent that started it, or else the home"]
```

Settings → Machines asks before it removes a machine that new delegations go to:

![Settings asks before it removes a machine](https://land-feed.caketroll.cloud/m/SolenesInc/attn/50ecc40af7a934139de8f11681ca43403df028f830d1aa9f552b60cf46e28d2c.png)

A group ends when its last machine leaves it. The same question comes then, under the list of groups:

![Settings asks before a group ends](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0250957f787e3695aa80f0f9ea87b14b261c390b3dec6452ad7764ad687c14ff.png)

Settings asks only about the agents of the profile you have open. An agent in another profile loses its choice too, without being named.

## Two smaller changes

**Stop sending new agents here**, on a machine's card, now goes back to `here`. It went to `auto`, so pressing Send and then Stop left the home sending work to any machine.

The setting `delegation_routing_enabled` is gone. The update deletes its saved value, and clears saved choices that already name nothing.
