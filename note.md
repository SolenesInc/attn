Every home now shows machine health. It was an experiment that you had to turn on under Settings; that switch is gone.

The title bar has a Machines button with one bar for each machine. A home with a single machine shows one short dash, in the row of tools at the top right:

![The title bar with the Machines button as a single dash](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c4f1f35f7e47e1a4bd363c92a369dee496384853ad87ac459cbe5ef8fc4d973e.png)

Click it to open the Machines tile, which draws each machine's load over the last minutes beside the processes that cause it. Settings → Machines shows a health word on each machine's row. In a terminal, `attn machine ls` lists the machines and `attn machine ps` lists what runs on one:

```
MACHINE   HEALTH   WHY   CPU         MEMORY                  DISK FREE   AGENTS   REACH
studio    ok             2.6 of 24   54 GB available of 67   1151 GB     0        here
```

The work is small enough to leave on. Each machine takes one reading of its load every 10 seconds, whether or not anyone looks, and keeps the last hour in memory. The app asks for those readings every 10 seconds for the button and every 2 seconds while the tile is open, and stops when its window is hidden.

The app now also asks at once when it connects again or its window is shown again. Before, it could show old health for up to 10 seconds.

A home that had stored the old setting loses that value when it updates, also if the value was "off". There is no switch that turns machine health off again.
