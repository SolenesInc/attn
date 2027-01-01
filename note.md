Each profile can now keep whether its queue is folded. A folded queue lists only the agents that wait for you, in order. Unfolded, it will also show the agents above each of them, as a tree, so that you see who asked for what. Unfolded is the default.

Nothing on screen changes yet. The desktop app and the phone get their Fold and Expand buttons in later landings, and both will read this one choice.

The choice is kept at home, and not in each app, so that folding the queue on the desktop folds it on the phone too. It belongs to the profile: folding the queue for work leaves the personal one as it was.

```mermaid
flowchart LR
  desktop[Desktop app] -- "sets queue.fold" --> home[Home, one value for each profile]
  home -- "tells" --> desktop
  home -. "later landing" .-> phone[Paired phones]
```

On or off settings could only belong to the whole home before. They can now belong to a profile. Home writes every spelling of yes as `true` in both cases.
