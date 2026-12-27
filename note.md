# A module's script can act without a press

A module's screen can now save its data and run commands whenever its script wants: from a timer, an animation frame, a hover, a drag or a press. Before, only a press counted, and one press allowed one command. A script that acted at any other time was refused.

The example game shows the difference. It could not save a best score when the game ended, because no key was pressed at that moment. It had to wait for the next key. Now it saves the score as the game ends.

The screen below ran the same three steps from a one-minute timer and from a hover: save a value, run the module's own command, and rename a session.

![A module's screen reports that its timer and its hover both saved data, ran its own command and renamed a session](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2fa16db906b2c49c0ba38cf918ca5cc99f97c239c53e82448827662552961a76.png)

```mermaid
flowchart LR
  T[Timer or frame] --> S[Module's script]
  H[Hover or drag] --> S
  P[Press] --> S
  S --> D[Save data]
  S --> O[The module's own command]
  S --> A[attn's command]
```

## What still holds

- A script runs no command while it draws or orders a list, because attn can run that code again at any time.
- A module's data still says who may change it, and commands still check their arguments.
- Commands that ask the person to confirm still ask, on the desktop and on the phone.
- A screen that nobody sees opens nothing in the window.

## Pictures pasted into a field

A pasted picture shows at once, while its upload to the home still runs. A command or a save that names the picture waits for the upload, and is refused if the upload fails. Every other command runs at once. Saves from one screen keep their order, so a save waits behind an earlier one that waits.

## The trade-off

A badly written module can now act in a loop, or while the mouse only moves. The person then undoes what it did or removes the module. The old rule prevented that, but it also stopped modules from doing ordinary work.

The phone app follows the same rule. Older phone apps still send a mark that says nobody pressed, and the home ignores it.
