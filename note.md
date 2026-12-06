Every phone-link handshake now mixes in ML-KEM-768. The phone sends a fresh ML-KEM key in msg1, and the home's ciphertext seeds the Noise psk, so a later break of X25519 does not open recorded phone traffic. New handshake kinds 3 and 4 carry it. The home still answers phones on today's app (kinds 1 and 2) and logs them as classical. A new phone that meets an older home says to update attn on the computer. To tell that case apart from a refusal, the home sends one empty `data` frame before it closes a refused hybrid handshake (see docs/internal/cloud-relay-contract.md).

The phone app no longer declares `ITSAppUsesNonExemptEncryption`, so App Store Connect asks the export-compliance question at the next upload.

![pair-queue](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fdf7e0a5549e36257e47ee9c0d6f96f2ab9884c98c7f511dbb7e81c4c3c74d19.png)

![relaunch-pairings](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2ebe17690445360d26958fac09df2b3dcca9c25b5e344ddde58b17d2d15c4297.png)
