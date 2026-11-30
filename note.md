The phone app is now the Effect UI app on both phones. It lives in `mobile/app` and `mobile/core`, and the Capacitor app, its plugins and Foldkit are gone. TestFlight already ships it as `codes.attn.mobile`. Android builds now reach the tester group `phones` through Firebase App Distribution on each `main` push that touches phone inputs, signed with the `attn-upload` key.

Porting the old app's tests caught two regressions in the new app, fixed here: Forget kept a pairing's composer drafts, and a session whose launch failed still read "launching" and left Send on. The new app also gets the old app's icon.

![The moved app on the Android emulator](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8e65b10f36354270b43cb9251236f32f102f59bfe34dabc5c33b6dd38179af80.png)
![attn's icon in the Android launcher](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e34ed991cd2a60b64429ef2e3c2ef44beae9fd273324edcf36720a13deae7f7a.png)
