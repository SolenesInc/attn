When you answer a waiting permission question from its review sheet on the phone and sending the answer fails, the failure bar now appears inside the review sheet instead of hiding behind it.

Previously, a failed answer showed only in the failure bar above the chat message box. Because the review sheet is a modal over the chat, that bar was hidden from sight and suppressed for screen readers, leaving the buttons to silently re-enable with no sign that the answer failed.

Now the chat screen remembers which waiting call an answer failure belongs to and displays that single failure state inside the review sheet directly beneath its header, outside the scroll area, while the sheet is open for that call. Dismissing the bar inside the sheet clears it everywhere; closing the sheet leaves the same bar above the message box; tapping an answer again clears it; and the sheet keeps your pattern pick and stays open. Failures from other calls or earlier actions never leak into a review sheet, and the failure bar announces itself politely to screen readers.

In light mode, the failure bar sits directly under the sheet header and stays pinned there as you scroll.

![Review sheet failure bar in light mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fe306bf7f62c48fd4bb5c5a211be9f7b5b9f5174a77276092823c1982016cdc6.png)

Tapping Details expands the underlying reason inline inside the sheet without closing it.

![Review sheet failure bar with details expanded in light mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bcd7c99d5e5ae564ed1aa61ce6e06051af816c9a2ccf1eeee61a9ad1ac3ef39d.png)

The same bar and expanded details in dark mode.

![Review sheet failure bar in dark mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bef400022bd3e6538ccc2a742a4bd10ec4197f33797aa42b5a8946a4e89d1b44.png)

![Review sheet failure bar with details expanded in dark mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2a360e822376ce940107600d51218d33c875f7033c5350ef2214b709d7ee11c6.png)
