# Every machine cleans up idle worktrees, after a warning that lists them

## One rule for idle worktrees on every machine

Every machine now removes a worktree that is idle past the limit, merged or not, after saving it. The experimental switch "Idle worktree cleanup" is gone, and so is the older rule that removed only merged worktrees.

The default idle time is now 7 days instead of 14. A machine where someone chose a number keeps that number.

The number of days now stands beside the switch that turns the cleanup off, in Settings, Files and locations:

![The worktree settings](https://land-feed.caketroll.cloud/m/SolenesInc/attn/44559f8bd43b0860e068072ef983f0093017cc1758e97797c6efa7c90e1ae8f6.png)

The Worktrees list still shows which branches are merged. The cleanup looks at each idle worktree once a day to learn it, but being merged no longer decides whether a worktree goes. It only spares it the 3-day wait before a machine's first cleanup.

What still keeps a worktree: a running session or an open seed in it, Keep, unfinished changes, and an outpost that cannot reach its home.

## The cleanup warning lists what is about to go

The warning before a machine's first cleanup now shows the worktrees it is about to delete, instead of a paragraph of text. "Keep all" keeps them, and "Undo" takes that back. Clicking one opens it in Worktrees.

![The warning under the bell](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d5c3c2c72df428e3653e4ed253e2a098c28de464675cbf26ac39726fbe456dda.png)

In Worktrees, each of them carries the tag "about to be deleted", and the word `deleting` in the filter finds them. `attn worktree list` says the same:

![Worktrees, filtered by deleting](https://land-feed.caketroll.cloud/m/SolenesInc/attn/daa097442986133a6546dc06aac21a906ca01cd275b491578c4e086db7d4ac33.png)

It works for another machine too. The app asks the home, and the home asks the machine that the warning names:

```mermaid
sequenceDiagram
  participant A as App
  participant H as Home
  participant O as Outpost
  A->>H: List or keep worktrees of this outpost
  H->>O: The same, with the profile that is looking
  O-->>H: Only that profile's worktrees
  H-->>A: The list
```

An outpost refuses the request when it cannot tell which profile worked where. The warning then says that the list is not available, instead of claiming that nothing is left to delete.

Merged worktrees go without the wait and are not on the list. The list is as fresh as the last hourly pass, so a worktree whose branch merges after that can stand on it for up to an hour and then go before the date.

## Worktrees that landed a change can be cleaned up

`land` leaves a private bookmark, `refs/worktree/land/main`, in every worktree it lands from. attn refused to save any worktree with a private bookmark, because removing the worktree would drop it. So a worktree that had landed something never went.

attn now looks at what the bookmark points to:

| The commit it points to | The worktree |
|---|---|
| A branch, local or remote, also reaches it | can go: nothing is lost |
| Nothing else reaches it | stays, as before |
