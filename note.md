On the phone, going back in a chat can now also return the files to how they were before the message. This is behind the experimental setting for going back in a chat, which stays off by default.

When you choose a message to go back to, the card says how many files in the chat's folder changed since: "3 files stay". Tap it and it reads "3 files go back". They only go when you tap, because the folder may hold work you want to keep. The colored squares show how the lines changed since then divide into written and taken out.

In the clip: the control is switched, the message is sent, and the three files on the computer return to their old content. ⇄ then brings back the turns and the files together. A stand-in for Claude answers here, so its replies only echo the question.

![Taking files back with the turns](https://land-feed.caketroll.cloud/m/SolenesInc/attn/aaa77c95b6ef2560ad3a8fa034ff31d2020a55f2f51935c521076e6a47a00175.mp4)

Before the tap, after it, the row left behind, and the chat with everything brought back:

![Four states](https://land-feed.caketroll.cloud/m/SolenesInc/attn/acc6926e837d71d360532cb3a2449b25663c562ae84dc980365b6cf36716950b.png)

When the files cannot go back, the card says why beside the control. Here a second agent works in the same folder, and its work would be lost. The same card in dark and light:

![The files stay, with the reason](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2aa5af1f6c9e9fbad6dc48b5d9a9e6017b08ed625e8a3a28ba9633854d61cc81.png)

```mermaid
sequenceDiagram
  participant P as Phone
  participant H as Home
  participant F as The chat's folder
  P->>H: what would going back to this message do to the files?
  H->>F: compare with the copy kept at that message
  H-->>P: 3 files change, or why they cannot
  P->>H: the new message, where to go back to, take the files
  H->>F: return the 3 files
```

The phone asks about the files again after a lost connection and after a send that did not go, and it keeps your choice meanwhile. The control is absent when no file changed, and on a home that runs an older attn. In a Codex chat the turns cannot be brought back, so the files cannot either.
