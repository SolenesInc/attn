A module can now draw attn's own title-bar parts in its title bar: the pill that says who waits, the chip for automation runs, the critical notice, and the numbered desktop chips. They look the same as in attn's bar and answer the same presses, and pointing at the pill or the runs chip opens attn's own list. Modules are experimental and off by default (`modules_enabled`). With them off, attn's bar looks and works as before.

The built-in Sessions module shows why this matters. A person can put it in place of attn's sidebar, and its title bar then takes the place of attn's. It used to draw its own copies: a pill with its own shorter list, and plain numbers for desktops. It had no runs chip and no critical notice, so a person who switched to it lost sight of both. It now asks attn for the real parts and only says what they show.

In each pair below, attn's bar is on top and the Sessions module's bar is under it, at three window widths:

![attn's title bar above the Sessions module's bar, at three widths](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0f69c65c674ec3d7f917c713360cae17d0f1c0dfd394fba7eee5804ecbcaff06.png)

The one part still missing is the shelf, the row of open tiles between the notice and the runs chip. That is why the module's chips sit further left. The module's bar also doesn't fold its chips together yet when the window is narrow. Both are separate, later steps.

Pointing at the pill opens the same list from both bars:

![The waiting list opened from each bar](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a8a78652923f01349132a962fa008bd72962f233a9d79d40116fbe25cb99b37a.png)

And so does the runs chip:

![The runs list opened from each bar](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b1d8d171fdef9542d8574bf5f4f9222cd763d52dda8f327fe4468d3f3c544d6d.png)

Each part is now built in one place, and both bars use it. The module says what a part shows. attn draws it, notes where it was drawn, and hangs its list there:

```mermaid
flowchart LR
  own["attn's title bar"] --> parts["attn's bar parts: pill, runs chip, notice, desktop chips"]
  module["A module's title bar"] -->|"ui.waitingPill, ui.runsChip, ui.criticalNotice, ui.desktopChip"| parts
  parts -->|"where the part was drawn"| peek["the one open list"]
  peek --> waiting["Waiting list"]
  peek --> runs["Runs list"]
```

A list opens only from a bar the person can see. An agent can drive a module's screen that is out of view, and that never opens or closes a list in front of the person. The same parts in a tile draw and can be pressed, but open no list. A module can replace what a press does with its own `onPress`.
