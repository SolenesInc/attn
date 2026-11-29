The Effect UI phone app gets push on Android: it registers an FCM token with every home that welcomes it, and its FirebaseMessagingService opens each sealed note with the phone's Noise secret (HPKE, as the iPhone extension does) and shows it tagged with the note's collapse id. The Cloud Relay contract and its conformance suite gain the additive push-token platform `fcm`; the home is unchanged, and Attn Cloud's FCM sender follows in SolenesInc/attn-cloud. iOS's native half (AttnPush, the NotificationService extension) comes next from the Mac; until then an iOS build shows no notification error.

Checked through real FCM on an Android emulator, with the app open and with its process killed:

![Ask push on Android](https://land-feed.caketroll.cloud/m/SolenesInc/attn/24f14fb29bc10ddd0cab3b8bd12ece135c172d8ce1245ee86c210050202b88f9.png)
![Push with the app process killed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/90bc06ab65457e652d9def5f3e74ae16cc0ba8a4b59777bfd1fd499de4eecdf2.png)
