The phone app now carries a native view that runs one scripted tile on Rune (`mobile/app/modules/attn-tile-view` over `native/crates/attn-tile-mobile`). No screen mounts it yet: it waits for the phone to show agent views (plot `s-77kjcb`, D9). Only a build made with `ATTN_TILE_PROOF=1` reaches it, on a proof screen that `scripts/ios-simulator/drive tile` and `scripts/android-emulator/drive tile` drive.

Every phone build now compiles the Rust library (pod script phase on iOS, a Gradle task on Android), and the TestFlight and App Distribution workflows install Rust with a cargo cache. Trade-off: the app grows by about 24.5 MB installed on each platform (+24.5 MB APK, +13.3 MB IPA). With no view mounted, launch time and memory match a build without the module, and Android never loads the library.

```mermaid
flowchart LR
  TS[Effect UI: src/TileView.ts] -->|Native.defineView| M[Expo module attn-tile-view<br/>Swift / Kotlin]
  M -->|C API / JNI| R[attn-tile-mobile]
  R --> L[rune::embed::LayerHost] --> T[attn-tile Scripts: fenced Luau VM]
```

Proof build, after dragging Card 0 to Doing (iOS simulator, then Android emulator):

![iOS](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f2f6ff7ff243c81f8b4f13e18a7e4618dd3303bec717babac2ae859a32f6c4bf.png)
![Android](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c8172905eb18b887c5c095baddab872280d1ee12cb4f57801be43319e9a5fd1a.png)
