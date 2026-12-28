# Five more features in the short product map, and checks that run almost three times faster

The product map of the `drive-attn` skill tells people and agents what each feature does and how to drive it. Callouts, keyboard shortcuts, agent state, the attention queue and Home were long files of steps to follow by hand. Each is now a card that takes a few minutes to read, with a file of checks that run: 113 checks in all. Ten of the 45 features have this form now.

The Home card, as the generated page shows it. The text is in full sentences, and the page turns the name of an action into its key:

![The Home card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/863a687e82536805f4e5d83e5b3b53c5dce284ddb52e99798498794eee3f8b67.png)

One command runs a feature's checks against a non-production instance:

```sh
. /tmp/drive-attn-<name>.env
drive home                       # every check of the feature
drive home --only "New on Home"  # one check, by words of its title
```

A step of a check now asks the app directly instead of starting Node first:

```mermaid
flowchart LR
  subgraph Before
    A[drive step] --> N["start Node, about 250 ms"] --> P1["app's port, 1 to 6 ms"]
  end
  subgraph After
    B[drive step] --> F["featuremap app, 9 ms in all"] --> P2["app's port"]
  end
```

| The same 35 checks, twice each way | Before | After |
| --- | --- | --- |
| Callouts and Palette | 432 s | 157 s |

Writing the checks also corrected what the map said. Examples: nothing in the app shows as "scheduled" any more, an approval does not flash, and an agent's snooze ends when its process ends. The tutorial's table of agent states is corrected too.

The checks also found a fault that people could meet, and this landing fixes it. After "Sort desktops", opening a new desktop by its number could fail when Home is off: the hidden Home and the first sorted desktop shared one place in the order. A new desktop now finds a free place after both, also in a profile that was sorted earlier.
