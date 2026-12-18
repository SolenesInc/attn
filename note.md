Quitting attn with browser tiles on Chromium (`browser_chromium_enabled`, off by default) now shuts Chromium down in order. A page's cookies, local storage and IndexedDB written 1 s before a quit come back after relaunch, and a quit can no longer tear a LevelDB log.

Before, a quit ended the app without CefShutdown: whatever pages wrote in their last seconds was lost, and a helper killed mid-write could tear a LevelDB log for good. The Rune fork now has `rune::nested_loop`, which lets Chromium's pump, nested inside `[NSApp run]`, return before the quit ends the app. attn runs CefShutdown there.

```mermaid
sequenceDiagram
    participant P as Person or osascript
    participant R as Rune
    participant A as attn (run.rs)
    participant C as Chromium
    P->>R: ⌘Q, menu Quit or Apple Event
    R->>R: start the quit; ignore will-terminate
    A->>A: pump about to wait and rune is quitting
    A->>C: close every DevTools window
    A->>C: quit_message_loop, wake the pump every 50 ms
    C-->>A: pump returns
    A->>C: CefShutdown, which writes pages' stores and prefs
    A->>R: nested_loop returns
    R->>R: on_quit, then exit
```

Trade-offs:
- Session storage is written but not restored: a restored tab starts with none, as on WebKit. Restoring it is `restored-chromium-tab-gets-back-session` (`s-z151qb`).
- Chromium's shutdown crashes on an extension added since the profile loaded, so a run of the app that adds one still quits without the shutdown, writing the cookies first, as every quit did before.
- A key press that the app menu's Quit item claims, read on the layout's ⌘ layer as AppKit reads key equivalents, goes to that Quit, so ⌘Q in DevTools no longer runs Chrome's own quit, which replaced winit's delegate and aborted the app.

Checked in the macOS VM on every quit path: 36 quits, each under 0.7 s, with no helper left, no crash report, and no LevelDB corruption. Clips of three paths are below; a macOS screen-recording prompt sits over the middle of each.

![cmdq-devtools](https://land-feed.caketroll.cloud/m/SolenesInc/attn/096cab32045f9b129c4d9f297e8b68a5e66f6bc5c208c0a27e127e178363e478.mp4)

![menu-quit](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0cc29763f24e13eecb0c53d7071a24e4e3f3abbeee0c2cdff0c8fbd8c887b850.mp4)

![appleevent-quit](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e1707d375c83ce24cacfc5d2d3e6bcf1b24151903e2f4be503b06569b20cb337.mp4)
