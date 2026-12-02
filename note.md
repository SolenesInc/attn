Native scenarios now capture the app's window only after it has drawn what the driver last read. The new automation action `drawn` waits for that frame, and `NativeAppDriver.screenshot` awaits it before every capture.

At the Rune rebuild's pin, the app reports ready about 0.9 s sooner, so native-sidebar-session captured the window before the frame that paints the open menu. In CI's soak, 39 of 40 captures were fully black. Paired soak on CI, 40 runs each: old pin 40/40 pass, new pin 0/40, new pin with this change 40/40. Receipts are on seed s-e2pwtn (linux-soak-receipts.md).

The macOS half of that seed (Quick Capture surfacing a hidden attn) needs a Rune fork row, and it lands separately once the fork's main moves.
