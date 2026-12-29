**attn no longer quits when a page asks for a passkey from a phone.**

In a Chromium browser tile, choosing "Use a phone or tablet" made macOS end attn, because attn had never said why it uses Bluetooth. macOS now asks the person. Allow, Don't Allow and Bluetooth off all leave attn running, and the page gets a normal error when the person cancels.

![macOS asks for Bluetooth](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ee49e522a3e13a66dc3c89b1d2a300216306fbbbbcdb69221765d97c6630a458.png)

The release check now fails a build without the Bluetooth usage text or entitlement. Settings also says where to find attn when you add it to 1Password; it wrongly said that only a Developer ID build works.

Not tested: a sign-in with a real phone, because the VM has no working Bluetooth. Touch ID and iCloud Keychain passkeys are still not offered.
