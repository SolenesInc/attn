Every garden now has beds, lenses and pulses. Until today they were behind an
experimental setting, `garden_v2_enabled`. The setting is gone, and so are the
views of the first Garden.

The garden opens on **Now**: the seeds that wait for you, and those an agent has
in hand. A bed groups seeds, for example by project. The line under a title is
the pulse, where the agent says how the work stands:

![The garden on Now, with one seed that waits and its pulse](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a76b2b260649919e70c283a2331cc2546c51cd322cac494d5e5aef0bf323cb9a.png)

When nothing needs you, the list says how many seeds are open and offers all of
them:

![An empty Now with the button Show all open](https://land-feed.caketroll.cloud/m/SolenesInc/attn/93d0ed6d3bbf149cb52e4bd7af379c7f162478c1d694f253896d80d94be1810e.png)

![All open seeds after the button](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9b6da29e01ddecd8b57642577d4f8aa11387c175e9f10698ff3225dc62de4470.png)

## Closing an agent no longer leaves its work behind

A growing seed is work in progress. What happens to it when its agent's session
closes now depends on who closes it, in every home:

```mermaid
flowchart TD
    close[A session that tends a growing seed closes] --> wait{Does the seed have an open wait?}
    wait -- yes --> keep[The seed stays with the session, and the end of the wait resumes it]
    wait -- no --> who{Who closes it?}
    who -- the user --> free[The seed stays growing, and any agent can take it]
    who -- another agent --> park[attn parks the seed and notes who closed the session and why]
    who -- the agent itself --> refuse[attn refuses until the agent settles the seed or sets a wait]
```

For example, an agent that tends two seeds and waits on the first is refused,
because its session would close and leave the second one with nobody. It parks or
finishes the second seed, or sets the first wait with `--stay`.

The guide has a new section on beds, lenses and pulses. It also corrects what it
said about an agent that compacts its conversation before it closes: unread mail
that would end the wait keeps the session open.

## What stays the same

A home that had turned the setting off gets the new Garden too, with its seeds as
they were. A small database upgrade removes the stored setting. The phone does not
show beds yet.
