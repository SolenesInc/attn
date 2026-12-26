# A module's screen can take a person through a review one step at a time

A module's own screen can now walk a person through a review, one item at a time. They keep or skip each item, see a summary at the end, and send every decision with one press. Agents' review surfaces already worked this way. In a module's screen, the same part, `ui.steps`, drew all its items in one stack, with no way to decide and no button to finish. It is behind the experimental surfaces setting.

This is a module that reviews two posts. The first item is shown, with its place in the review and **Back**, **Skip** and **Keep & next**:

![The first of two posts](https://land-feed.caketroll.cloud/m/SolenesInc/attn/86a16681bdada312aed418ac30ad56fa626d487caf5fca081b818494f53565f2.png)

After the last item comes the summary. It says what was kept and what was skipped, and the module names the last button:

![The summary, with one post skipped and one kept](https://land-feed.caketroll.cloud/m/SolenesInc/attn/34d8f0662c7fc707b8f1d4105ec78614c19fb7a344ffd9ec5166f08da71153b5.png)

## What the module hears

The items can hold fields, checks and pickers. When the person submits, the module gets one answer:

```lua
ui.steps({ key = "review", submit = "Finish", onSubmit = function(event)
	event.items.rome.verdict        -- "keep" or "skip"
	event.values["rome-title"]      -- what the person typed
end }, {
	ui.col({ key = "rome", label = "Trip to Rome" }, { ui.field({ key = "rome-title" }) }),
	ui.col({ key = "oslo", label = "Trip to Oslo" }, { ui.field({ key = "oslo-title" }) }),
})
```

What the person typed is kept while they move between items, and the answer covers items that are not on screen when they submit.

## Staying with the item the person sees

A screen can change while someone reviews it. attn remembers the item by its key, not by its position:

```mermaid
sequenceDiagram
    participant P as Person
    participant A as attn
    participant M as Module
    A->>P: shows Rome, item 1 of 2
    M->>A: adds Paris before Rome
    A->>P: still shows Rome, now item 2 of 3
    P->>A: Keep
    A->>M: on submit, Rome is kept
```

Agents' review surfaces had this wrong, on the desktop and on the phone. If an agent added an item before the first one, the new item took its place, and Keep decided about the wrong one. They now follow the same rule.

This is why each item needs a key of its own. When one is missing or used twice, the module's tile says so instead of guessing.

## Items that are not shown

attn builds every item, so that it can collect what each one holds, but draws only one. A shortcut, menu or popover inside an item that is not shown does nothing until its turn comes. That also holds for a review inside a list's row.
