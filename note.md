# The Machines tile stays on one machine

The Machines tile shows every computer that runs your agents, and under them the
processes of one chosen machine. Until you chose a machine yourself, the tile
followed whichever machine was in the worst health. Under load, two machines can
trade that place several times a minute. Each time, the tile jumped to the other
machine, emptied its process list and asked again, so it looked as if it kept
flashing.

The tile now picks the machine in the worst health once, when it opens, and stays
there until you choose another. Its process list stays filled while the machines'
health changes around it.

With two machines that trade places:

| Moment | Before | Now |
| --- | --- | --- |
| The tile opens, `oma` is strained | shows `oma` | shows `oma` |
| `oma` recovers, `ai-sandbox` turns busy | jumps to `ai-sandbox`, list empties and refills | stays on `oma`, its health turns `ok` |
| You click `ai-sandbox` | stays on `ai-sandbox` | stays on `ai-sandbox` |

In 6.4 minutes of real load on three machines, the old rule would have changed the
machine 16 times.

The trade-off: closing the tile forgets the machine, even one you clicked. The next
time you open it, it starts again on the machine that needs attention most.

The tile also loses a paragraph. It named every agent whose delegations go to another
machine than the default, which with 22 such agents filled several lines above the
machines. Each of those agents already shows its own route in its tile's header, so
nothing is lost but the list.

Before, with one such agent:

![The tile with the sentence about routed agents](https://land-feed.caketroll.cloud/m/SolenesInc/attn/53aab141533628bddf32b7c70cb1930637abd4ff1cc40a3f35e5e81848cd0f94.png)

After, the machines follow the routing choice directly:

![The tile without the sentence](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d379505014cefb484d37bff95fb3fbc0d92917c4a674e084a854f461bcf265fa.png)
