# Phone: failure banner, waiting messages, and refused-pick bar

The phone app now shows run failures and refused model/mode picks with the same structure and locked sentences as the desktop app, over Home Gateway API 58.

## What changed

- **Home Gateway API 58**: `HomeGatewaySession.failure` and `HomeGatewaySession.pick_failure` (gated on `api >= 58`), `SubmitResult.failure` (gated on `api >= 58`), and `cmd: "chat_dismiss_failure"` with optional `target: "run" | "pick"`. Older phones (`api < 58`) receive the unchanged wire format, and this phone degrades cleanly against older homes (`api 10..57`).
- **Chat list and header mark**: Failed idle/waiting chats (run failure or pick failure) show a red dot and group under **Your turn** in Queue, ChatScreen header, Bots, and mentions.
- **Run failure cards, folded lines, and scrolled-away bar**: Standing run failures render a card in the timeline with `Details`, `Compact` (for `context_full`), and `×` dismiss, plus a red bar above the composer when scrolled away or when no `End` row exists (`storage_failed`, including mid-run `working` or unreadable logs). Past failures fold to a single line that keeps `×` while the chat still carries its mark (such as an expired `rate_limited` failure). Earlier branches (`away`) fold failures and never mutate the live chat.
- **Refused-pick bar and send/action refusals**: `ChatState.pick_failure` renders its own bar above the composer (independent of working state and alongside run failures) and dismisses via `target: "pick"`. Refused sends and actions render in a dismissible bar above the composer, keeping returned/refused words in place without losing or double-sending them.
- **Stopping state**: `ChatState.stoppingSince` drives the disabled `Stopping` button and `"Stopping for Ns"` elapsed indicator across devices, with local press clock fallback until it arrives or on older homes.

## Android emulator captures

Queue list with failed chats grouped under Your turn (light and dark):

![Queue light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/44ca7ccce8ac4e72755cdb9f0d0ab55d0ace09654c3eeea0e634ae9df29d40b3.png)
![Queue dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d4ccf24451ed4e2792b637e72198e7bcc1f88f791cf43ce53b986e963893928f.png)

Signed-out failure card with a waiting queued message, and with Details expanded:

![Signed-out card light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a29d0af06e48765c6841239a41f7d6414eebd09efe3e43429d8455c6f00aefe8.png)
![Signed-out card details dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/455c16a8e75cdbf4cc3bc5d601be443507a058e0ff5cf72049194fd29ee698a0.png)

Scrolled-away standing failure bar above the composer:

![Standing failure bar light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/999dd0f8b8434fae244e3ebcb710ded93e708931bb55290576d92f335f9f30df.png)
![Standing failure bar dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e7b18458c8d0429cac8fde271d6c0fdf80c02413cc5075cd42d9f34fe1121cec.png)

Failed run with returned messages preserved in the composer, and `context_full` card with `Compact`:

![Returned messages light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/da82dc89932ac836f0ccd790d84524f991368e6e1f8d9a4a8f87b90534a3e74d.png)
![Context full card dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c476826c54432f95a112e8cf73392b01593d4452cd8412d0cda0fd9ecbfd98fe.png)

Scene 16: refused key card without Continue, Choose a model refusal bar, and OpenCode Go rate-limit refusal with Details open:

![Scene 16 no model light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b39a6f97a19d707628b83ce5529698b25db16a65b0870925ab9622a3a758d7e4.png)
![Scene 16 Go limit details dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/88e33bcc7f68287dbac9ba2b7a519fdc51537b9636e6fa490ae21f243e29ec01.png)

Refused model-switch pick bar (`ChatState.pick_failure`) above the composer, closed and with Details open:

![Pick failure bar light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dc59875ec77d5088aea1a4b70e92a61f95b4919016df73dd9b56d4b556787751.png)
![Pick failure bar details dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/042328e1cb2352a5ede3d446d47544959e5fedeb99c1eb37fd984380f5cfb2d1.png)
