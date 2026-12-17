**Chrome DevTools for browser tiles on Chromium (experimental).** With `browser_chromium_enabled` on, the tile header's DevTools button or ⌥⌘I on the focused page opens or closes DevTools for the shown tab. They follow tab switches and close with their tab or tile.

DevTools open in Chromium's own window, not docked: on CEF 158 for macOS, a docked DevTools view crashes the app. With the setting off nothing changes: no button, and WebKit pages still receive ⌥⌘I.

![DevTools from the header and the key, picking an element, following a tab switch](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9bf9d44f1f10657f59bb887eb597f121a34223596038ef714c121e9f0024438a.mp4)
