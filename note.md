**Quitting attn with Chromium running no longer crashes** (behind `browser_chromium_enabled`, off by default).

The fix that landed before this one (83bedf409) ended Chromium's pump from inside the quit key's winit handler. `CefQuitMessageLoop` posts will-terminate at once, and winit panics when that arrives inside a handler. So ⌘Q, menu Quit and Apple Event quit all aborted with a crash report. The quit hooks never ran, and a cookie set just before the quit was lost. Before 83bedf409, ⌘Q hung.

Now a run-loop observer ends the pump outside any handler, once rune's quit has started. It flushes the cookies first, then calls `CefQuitMessageLoop`. `quit_asked`, `run::leave` and `ask_to_quit` are gone. The native-browser quit step now fails when the app dies by a signal.

```mermaid
sequenceDiagram
  participant K as ⌘Q (tx.quit)
  participant P as Chromium pump
  participant O as Observer
  participant R as rune quit
  K->>R: quit starts
  P->>O: about to wait
  O->>O: flush cookies
  O->>P: CefQuitMessageLoop
  P->>R: will-terminate → hooks → exit
```

Trade-off: there's still no CefShutdown, so local storage written just before a quit can be lost. browser.md says so, and a follow-up seed covers an orderly shutdown.

Checked in the macOS VM on this build: ⌘Q with a page shown, a focused page, a tab popup open and the tile popped out, plus menu Quit, Apple Event quit and 3 relaunch cycles. Every quit exits in 152–541 ms with 0 helpers left, 0 crash reports and the cookie kept. On main, the same ⌘Q and Apple Event quit aborted.

![cmdq-tab-popup-18ceda38b](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ee8a8112593c20f5a49c09ecf8aa75c257701b741e7a2ce61d9864017d3a2ade.mp4)

![menu-quit-18ceda38b](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2dbc003bd297d064809378be1e4af02ca2bffbef812e4aa1a790a1feb2ffd06c.mp4)
