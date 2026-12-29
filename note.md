# See every worker of a bot in one list

A bot can start other agents to do parts of its work. attn calls them workers. The chat shows the workers of one request in a line under it, so to find one from last week you had to scroll back to it. A worker that a routine started had no line at all.

A bot's details now have a tab, Workers, with all of them. Those that wait for you come first, then those at work, then the finished ones:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d19c71b7669c960f13dbaa32ec6e2d68dfa4b39a9c43ac67822d3e6458ec1907.png)

Workers that were started for one request share a row, with how many are done. Press the row and they fold out. Only the shared row has the hopping dots, so a long list does not flicker:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a08b0c97a2b8ac2904de0f0f3438376c04279e8d466895866613d8cf961db8d0.png)

The workers of a routine share a row too, which shows what the newest one found. The search looks through what the workers were asked and what came of it.

What a press opens depends on the worker:

```mermaid
flowchart LR
    row[Press a worker's row] --> q{Does it wait for you?}
    q -- yes --> ask[Its question]
    q -- no --> open{Is it still open?}
    open -- yes --> beside[The worker, beside the bot's chat]
    open -- no --> gone{Is its conversation deleted?}
    gone -- no --> card[Its card, with Resume]
    gone -- yes --> seed[Its seed: the task and the result]
```

The "i" in the chat's header opens the details on this tab while a worker is busy, and as before when none is.

A finished worker shows and sorts by the time it finished. While any worker of a row is still at work, the row shows how long ago the newest of them started.

The list reads the newest 200 open and the newest 200 finished workers. Older ones are not in it yet, and the search still finds them. Loading them on scrolling comes next.
