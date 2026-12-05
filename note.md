Phone: an ask's note, a written answer and a seed note stay above the keyboard

Focusing a field on an ask, a seed or Pairings left it under the software keyboard, so you couldn't read what you typed. Every screen but a session renders through `Page`, which now makes room for the keyboard on each platform:

- **Android**: edge-to-edge means the window never resizes, so `Page` pads itself above the keyboard with the kit's `KeyboardAvoidingView`, as the session composer does. The page's ScrollView shrinks and scrolls the focused field into view, and the field grows upward as you type.
- **iOS**: that padding doesn't scroll the field into view, so the page's ScrollView sets `automaticallyAdjustKeyboardInsets`. The ScrollView insets itself by the keyboard and scrolls the caret above it. The `KeyboardAvoidingView` stays off on iOS, or the room would be made twice.

The iOS proof's `asks` step (`scripts/ios-simulator/drive asks`) now taps the ask's note and fails while it stays under the keyboard. It fails on the old code.

Still open on iOS, next landing: a multiline field doesn't grow as you type, so a third line scrolls inside the field, under the suggestion bar.

| | Before | After |
|---|---|---|
| Android | ![android before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e53e754a0412c1bb47e96c66ef8a1ede98c5c8b88f43ef5a5c4dfa380db5f8f8.png) | ![android after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8e32ca5b5b20076ffbb24ff86c7d4ccdd5fa31610eb4e1cf0d3e62bf639adeb5.png) |
| iOS | ![ios before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e5141ff06b465fc07bdc5989619f7ebd4565fe9f6c546354a6e2655b359b67ea.png) | ![ios after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3f4d6f3ee661b2bcffcd12b27aff044c1dd0490ee0b7c8476201ec76317ed608.png) |
