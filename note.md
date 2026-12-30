attn keeps a product map: one short card per feature that tells an agent every way into the feature and its traps, and a file of checks that prove the behaviour on a throwaway attn. The cards replaced long pages. A comparison of each old page with its card showed that small things had been lost on the way. This change puts them back in 19 features.

```mermaid
flowchart LR
  old["Old long page"] --> trace["Every behaviour<br/>looked up in the code"]
  trace -->|a check can show it| check["14 new checks,<br/>steps in many others"]
  trace -->|only a person can see it| card["A sentence on the card"]
  trace -->|no longer true| drop["Left out"]
```

Some of what the checks now prove:

- **Garden:** "All" leaves out seeds that an automation planted, a bed can be renamed and removed, and a wait on a pull request takes over the watch that the agent had on it.
- **Launcher:** closing a failed launch removes the worktree that it made, unless a terminal runs there.
- **App:** when its daemon cannot start, the app says why and keeps trying.
- **Terminals:** a picture that a program places with kitty's Unicode placeholders is drawn, scrolls, and disappears.

```
$ drive garden --only "All leaves out"
garden
  ✓ All leaves out the seed of an automation, which the Automations row and a search for bed:automations show
```

Four features used a stand-in for Claude Code that did not say its version, which attn now refuses. Those checks failed on main, and work again.

The cards also name three faults that turned up in attn. Only the left half of the sidebar's edge can be dragged where a tile draws over the right half. When an agent gives the same reply twice, only the first copy can be annotated. The list of shortcuts still says "queue mode" for the attention queue. This change does not fix them.
