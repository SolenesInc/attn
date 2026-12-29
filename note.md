Multi-select chat photos now stay in the order you picked them even when a later upload finishes first or an earlier one fails and retries. Unsent chat and ask attachments removed while the home is offline—or when the connection drops mid-discard—are now discarded on the next reconnect instead of leaking on the home.

## Keeping picked photo order intact

Previously, ready chat pictures and in-flight uploads lived in two separate arrays, and each completed upload was appended to the end of the ready list. If you picked `before.jpg` and `after.jpg` and typed `Use [Picture 1] as before, [Picture 2] as after.`, finishing `after.jpg` first moved it ahead of `before.jpg` in the tray, gallery, synced draft, and submitted prompt.

Each chat draft now keeps an explicit picture order for the main draft (`pictureOrder`) and a separate one for message-edit mode (`editPictureOrder`):

- The preview tray, gallery, synced draft, and submit path all read the same ordered slot list (`orderedPictures`).
- Finishing a later photo early saves it to the synced draft immediately so ready pictures are never lost or blocked if another upload fails, while holding its visual slot until earlier uploads finish.
- Retrying a failed upload with a fresh UUID replaces its ID in place in the order.
- Removing either a ready or pending picture renumbers `[Picture N]` references using the combined ordered slots so remaining references stay aligned.
- Desktop draft updates update only the main draft's order, and leaving message-edit mode merges edited ready and pending pictures ahead of the main draft in their combined order.

```mermaid
flowchart LR
  Pick["Pick before.jpg, after.jpg\norder: [before, after]"] --> Fast["after.jpg finishes first\nready: [after], pending: [before]"]
  Fast --> Preview["Tray & gallery keep [before, after]\nDraft syncs [after] so it is never lost"]
  Preview --> Retry["before.jpg fails & retries\nfresh id replaces before in place"]
  Retry --> Done["before2 finishes\nready & submit: [before2, after]"]
```

## Cleaning up unsent discards across disconnects

Previously, `Phone.discardAttachment` ignored failures from `link.request`. Removing a partially uploaded file or photo while the home was offline—or losing the connection while `attachment_discard` was in flight—deleted the local staged file on the phone but never asked the home to discard the partial `OF_CHAT` or `OF_ASK` upload after reconnecting.

`Phone.discardAttachment` now returns a structured outcome (`done`, `refused`, or `lost`), and `Owner` retains pending unsent discards in memory per pairing (`pendingDiscards`, keyed by attachment ID with an attempt counter):

```mermaid
stateDiagram-v2
  [*] --> Waiting: Removed while offline
  [*] --> Sending: Removed while online (attempt 1)
  Waiting --> Sending: WelcomedByHome (attempt + 1)
  Sending --> Cleared: done or permanent refused
  Sending --> Waiting: lost (wait for next reconnect)
  Waiting --> Cleared: Unpair / Forget / revoked
  Sending --> Cleared: Unpair / Forget / revoked
```

Only unsent phone uploads ever enter `pendingDiscards`; sent chat pictures and desktop pictures are never queued or discarded. There is no polling and no new persistent storage—pending discards flush once when `WelcomedByHome` reconnects on api 54+.
