The phone app's platform-free code (the link to the home, Noise, the Home Gateway types, the queue, asks, the garden and the terminal) now lives in `mobile-next/core`, a package that `mobile/` links. The Effect UI native rebuild links the same copy next, so the two apps share one implementation until the cutover. Behaviour is unchanged: the same 215 tests pass, split 117 in the core and 98 in `mobile/`, and the built app renders pixel-identically.

Noise now takes its X25519 and ChaCha20-Poly1305 primitives as an argument (`NoiseCrypto`), so each app brings its native crypto. `mobile/` dedupes `effect` and `@noble/*` in Vite. Without that, the bundle would carry a second `effect` (620 kB grows to 730 kB). `make check-mobile`, CI's mobile job and the land gate check the core too, and TestFlight builds on core changes.

![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a1a0e8f586511fe21e7b83fd8af6e3212415aa728beae179a7b2943d884017de.png)
