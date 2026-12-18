With browser tiles on Chromium (`browser_chromium_enabled`, off by default), a tab restored after attn quits and relaunches now reads back the session storage its page held, as Chrome does. A sign-in step, a draft or a wizard kept in `sessionStorage` no longer starts over. New tabs and tabs a link opens still start empty, and WebKit tiles are unchanged.

```mermaid
%%{init: {"theme":"base","themeVariables":{"darkMode":true,"background":"#1e1e2e","fontFamily":"Inter, system-ui, sans-serif","primaryColor":"#313244","primaryTextColor":"#cdd6f4","primaryBorderColor":"#585b70","secondaryColor":"#45475a","tertiaryColor":"#181825","mainBkg":"#313244","nodeBorder":"#585b70","textColor":"#cdd6f4","lineColor":"#7f849c","edgeLabelBackground":"#1e1e2e","clusterBkg":"#181825","clusterBorder":"#45475a"},"themeCSS":"marker circle{fill:#1e1e2e;stroke:#7f849c}"}}%%
sequenceDiagram
  participant Q as Quit
  participant P as Loaded tab
  participant F as attn-session-storage
  participant R as Restored tab
  Q->>P: read sessionStorage over DevTools (at most 0.5 s)
  P-->>Q: origin and items
  Q->>F: one file per tile, then Chromium shuts down
  R->>F: take the tile's file as its page opens
  R->>R: start on about:blank, Page.enable, add seeding script
  R->>R: load the address, drop about:blank from history
  R->>R: page of the kept origin loaded: Page.disable ends the script
```

Trade-off: CEF 158 cannot hand a new browser an old storage namespace, so this goes through Chrome's DevTools protocol. A quit waits up to 0.5 s for a page that does not answer, and that page's session storage is lost. A restored tab keeps its entry until its origin loads, so a relaunch with the server down loses nothing. Cross-site frames, a crash, Force Quit, and a tile whose page closes during the run still lose it.

Checked in the macOS VM on Chromium (setting on): Cmd+Q, menu Quit and Apple Event quits, two tabs of one origin, a popup tab, a popped-out tile, DevTools open, a hung page, a relaunch with the server down, 21 repeated quits; idle CPU unchanged.

![Cmd+Q, relaunch, the restored tab reads its session storage](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d120817a41dc07745658fe9bdec1ce3e61cde16ea2a0f106d0a3594ba310239f.mp4)
![Cmd+Q from a popped-out tile](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c0fc917fbfbe06299cedfff0b129c471614a14faa23a4bf77772f40ebe85a8c5.mp4)
