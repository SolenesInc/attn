# Project pending chat pictures out of synced and persisted partial drafts (F15)

When a chat draft contains both uploaded pictures and an in-flight or failed upload, the phone previously synced and persisted raw composer text containing `[Picture N]` references whose slots were omitted from the partial `images` list. Another device, desktop, or a restarted phone then saw stale or misnumbered `[Picture N]` references (for example `[Picture 2]` when only 1 uploaded image existed, or `[Picture 1]` pointing at the wrong picture).

```mermaid
flowchart LR
  Live["Live draft text + uploaded + pending slots"]
  Live -->|"keep unchanged in composer"| Composer["On-screen composer"]
  Live -->|"project out pending slots\n(preserve code spans)"| Sync["chat_draft_save & persisted draft"]
  Sync -->|"same-snapshot echo\n(higher generation)"| KeepLive["Advance generation,\nkeep live text & pending"]
  Sync -->|"differing desktop edit"| Lift["Lift [Picture N] refs\ninto combined slot order"]
```

## Changes

- [`mobile/app/src/chatDrafts.ts`](mobile/app/src/chatDrafts.ts): Added `projectedWords`, `syncedWords`, and `persistedWords` to project pending (uploading or failed) picture slots out of `chat_draft_save` payloads and persisted drafts (`main` and `look.edits`) while leaving live composer text intact, preserving backtick code spans, ignoring same-snapshot higher-generation echoes without dropping pending state, and lifting differing desktop edits back into the combined slot order.
- [`mobile/app/src/Chat.play.test.ts`](mobile/app/src/Chat.play.test.ts): Added a deterministic Play regression covering partial sync projection, code-span preservation, lost-reply reconnect reconciliation, higher-generation echo generation advancement, differing desktop edit renumbering while a pending photo sits before an uploaded one, retry restoration, fresh phone delivery of a synced partial draft, and restart persistence for both main and edit drafts.

## Refreshed C5 verification (`636d156367`, rebased cleanly as `f7b32407f2`)

Refreshed both Android 15 (`emulator-5588`, Release APK) and iOS 26.5 (`iPhone 17 Pro` Simulator, Release build) end-to-end against `TestTheNativeAppShowsPhoneAttachmentsAcrossTheRelay`, verifying tray -> gallery -> sent -> desktop picture order after F13 and static ready-screen idle behavior (`dumpsys gfxinfo`: `0` frames rendered over 2.5s on Android; `top -l 2 -s 2`: `0.1%` CPU, `0 IDLEW`, flat `45 MB` footprint on iOS).

![iOS ready chat tray with Picture 1, EXIF-6 Picture 2, and PDF](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8cb9040bcd7202c9db9ff9f8b621a7010ec3f288d659bc9b53f5f27b79142f1d.png)
![iOS ZoomView gallery 1 of 2 · Picture 1](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5fc40824e57cf210627333419932efe74d38d9420dbbd421401530e01c1b7ce2.png)
![iOS sent chat bubble with both pictures and PDF](https://land-feed.caketroll.cloud/m/SolenesInc/attn/43c843327af672c9dca248a6327aa44ae5709eac6e27e5af823cac62e0855b65.png)
![Android ready chat tray with Picture 1, EXIF-6 Picture 2, and PDF](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c559b1c1505b1b6c68bc07a9009cdeb0bbb3aeca7f1bdc847d1feffb019964e9.png)
![Android ZoomView gallery 1 of 2 · Picture 1](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8fd107d6b30bb19c8ddaac78c8580e33acabcb9b2e6309d84dbf73d06846db12.png)
![Android sent chat bubble (Picture 1 rendered, Picture 2 mid-load; both confirmed finished on desktop)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2c1d6409ac9d01cf80fa0194556131024a94a202b60eb45b86b37877135f6085.png)
