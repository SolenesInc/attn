Main's Linux build is green again: clippy found one more unused function, `origin` in the browser tile's permissions code, which landed while 5a6e5923c9 was in its gate.

Its only caller is the Chromium host, which compiles only on macOS, so it and its test now live there. No behaviour changes. That test now runs in macOS CI only.
