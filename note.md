The Effect UI phone app starts in `mobile-next/app`: React Native 0.88 on Hermes, built with Expo prebuild, running the shared core in `mobile-next/core`. It pairs by QR code or pasted code, shows the live queue with crew at the top, and lists Pairings with Forget. TestFlight still ships `mobile/`; this is a development build (`codes.attn.next`) that the next slices grow toward replacing it. `make check-mobile` and CI's mobile job now check it.

Paired with a real home on the Android emulator, and on the queue after a restart:

![queue, live](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7a32353a36d6cf04018b6357dfad1f3112dc4474d612f25201a117ec30826272.png)
![queue after restart](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fb0f25d40aecbdd26cdd2d121206dc0bdae1e800952f3e29c91008078b727725.png)
![iOS Simulator, Xcode 26.6](https://land-feed.caketroll.cloud/m/SolenesInc/attn/12d458b5d09a262410051c6358295a00ef4ee3693d141a4556b5a5225e0da5fc.png)
