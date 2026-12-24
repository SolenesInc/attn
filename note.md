# Module cards work in phone chats

A module can put a card in a chat: a small live screen that it draws with a script. On the phone such a card used to show only one line of text. Now it draws as on the computer, changes when the module's data changes, takes presses and typing, and runs its commands.

On the iPhone: a vote, a change that arrives from the home, a refusal with its reason, and a note typed into the card.

![A card on the iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/eddcc65ac4c70b095b16857c9450e625a3ae289dfdecd2e80a1689a6ac7b452c.mp4)

The same card on Android, where the person also moves to the chat's own message box and back.

![A card on Android](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f4a81c8337d5fb16cbf9c0e226b9440b5d48b89a219c372b9fbeb089f77cfb02.mp4)

## How it works

The phone runs the card's script itself, with the same drawing library as the desktop. The home sends the script and the data only while the phone shows a card of that module, and only for the profile the phone is paired with.

```mermaid
sequenceDiagram
  participant P as Phone
  participant H as Home
  P->>H: watch the module (its card came into view)
  H->>P: scripts, the module's data and the parts of attn's data that scripts read
  Note over P: the script draws the card
  H->>P: only what changed
  P->>H: run a command, as the person
  H->>P: ok, refused with a reason, or unknown
  P->>H: stop watching (the card is gone)
```

A command runs on the home with the desktop's checks, and asks for confirmation where the desktop does. A command that opens something opens the phone's own page. Only a command that acts on the desktop app's window is refused, and the card says so.

A hidden text field of the phone's own holds the keyboard and passes its text to the card. The chat scrolls so that the field stays above the keyboard and clear of the round "scroll to end" button.

![A long note in a card, clear of the button](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6be78513776bd0aa84052da10f4f982a3e2a68cb5d9bcbe4c23bd1f0b40cb6bc.png)

## Many cards in one chat

Creating a card's view is slow, so the phone creates one at a time, from the bottom of the screen up, and only for cards in view. Until its turn, a card shows its line of text. This is the same chat with 12 cards, opened twice before and twice after on an Android emulator that draws without a graphics card:

| | Before | After |
|---|---|---|
| Views created on opening | 10 and 10 | 3 and 4 |
| Longest time the app did not respond | 10.5 s and 12.9 s | 1.2 s and 1.2 s |

A card that does not change draws nothing, and a card scrolled out of view runs no script.

## Limits

- One view still takes about 1 s on that emulator, and about 4 s when the machine is busy. No real phone was measured.
- In a card, flags draw as two letters on Android, and Chinese and Japanese draw as boxes on the iPhone.
- The iPhone app grows by 10.3 MB, because it now carries an emoji font for cards.
- The Android test for fast typing needs an emulator, so CI does not run it.
- The iPhone recording is from before cards were created one at a time.
