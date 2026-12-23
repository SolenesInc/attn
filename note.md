Main's Linux build is green again: clippy no longer finds dead code in the browser tile's downloads.

Five helpers in `browser/downloads.rs` were called only by the Chromium host, which compiles only on macOS. They and their two unit tests now live in `browser/cef/downloads.rs`, beside that caller. No behaviour changes. The trade-off: those two tests now run in macOS CI only.
