Phone on iOS: a note, a written answer or a seed note grows as you type and stays above the keyboard

After the previous landing, the field scrolled into view on focus. But on iOS it kept its starting height, so a third line scrolled inside it, under the keyboard's suggestion bar.

Why: React Native 0.88 on iOS measures a text input by its `text` prop until that prop first changes. A field that starts empty never writes the state that carries typed text into layout. React Native's own `TextInput` sends the typed text back as `text` on every change, so it never notices. Our kit (`@effect/ui-native`) didn't send it back.

The fix is in the repo's kit patch (`mobile/app/patches/@effect__ui-native@0.0.0.patch`). The input kind now keeps two facts apart, as React Native does:

| Fact | Follows | Sent as |
|---|---|---|
| `text` prop | the model, typed text included | a prop, with `mostRecentEventCount` |
| what native shows | typing, and any command | `setTextAndSelection`, only when the model differs from it |

Typing never resets the field: native skips text equal to what it shows. Android grew its fields already and behaves as before. A paired typing check on both builds gave identical text.

A multiline `Field` now has `scrollEnabled: false`. It grows to fit, so UIKit scrolls the page, not the field, to keep the caret above the keyboard.

`scripts/ios-simulator/drive asks` types five lines into the ask's note. Each line must show more of the note above the keyboard, and the note must then hold exactly what was typed. On the previous commit it fails at the second line.

`mobile/app/AGENTS.md` now says what each fix in the kit patch is for.

| iOS before (main) | iOS after |
|---|---|
| ![third line under the bar](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8bf5c904a61a9290b80259c5b538842832a71d5500d168db6d6625c13b63d245.png) | ![five lines above the keyboard](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4048d66e6fcf3906f6247c4f6ea2a2ad640adece09bc8ab977324673f0b1c478.png) |
