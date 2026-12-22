Module screens and surfaces no longer run through the app's view code. The host that runs their scripts now lives in `scripts.rs` as `state.scripts`. Nothing changes on screen.

This is the first of three landings that remove views from attn. With this move done, the view code can go without touching what modules use.
