You can now attach photos and files from the phone app in both chats and asks.

In a chat, tapping **Attach** beside the message field opens an in-window sheet with **Photo Library**, **Take photo**, **Choose file**, and **Paste photo**. Picked photos appear right away as thumbnails with upload progress and full-screen gallery zoom, while non-image files upload in chunks and become separate file chips once the home copies them to the chat host (`chat_file_bring`). Typed prose stays separate from brought file paths, **Send**/**Steer**/**Queue** wait until every upload finishes, and pictures or files can be sent without words.

In an ask, file questions (`:::question-file`) and the reply **Note** get the same **Attach** control and preview strip on homes speaking Home Gateway api 54 or newer. Homes below api 54 hide **Attach** in chats and ask notes and keep directing file questions to the computer. Answered asks also deduplicate per-question filenames from the note's file list while preserving repeated filenames with distinct keys.

## How attachments move from phone to home

The app state owner (`Owner`) tracks pending uploads separately from synced draft text and pictures so local file URIs never leak into persisted drafts or cross pairings. When a user removes an unsent attachment, the phone discards only uploads it created (`attachment_discard`) and never discards pictures that came from the desktop or an earlier message. If a connection drops mid-upload, active transfers resume under the same attachment id; re-uploading an expired or discarded attachment allocates a fresh id.

```mermaid
flowchart LR
  Pick["In-window Attach sheet\n(Photo Library / Camera / File / Paste)"] --> Stage["Native AttnFiles\nstage & normalize"]
  Stage --> Upload["Chunked attachment_put\n(local thumbnail + progress)"]
  Upload -->|"Chat image"| DraftPic["Synced chat draft picture\n(safe discard while unsent)"]
  Upload -->|"Chat file"| Bring["chat_file_bring\n(separate file chip)"]
  Upload -->|"Ask question or note"| AskReady["Ready ask attachment\n(sent on ask_answer)"]
  DraftPic --> SendChat["chat_send"]
  Bring --> SendChat
```

Two platform issues surfaced during live iOS 26.5 Simulator testing and are fixed here alongside the native review cleanups:

- **iOS presenter and pasteboard**: replaced the guessed `Task.sleep` retry loop with `transitionCoordinator` dismissal waiting, validated the presenting view controller before presentation instead of trusting `controller.presentingViewController` synchronously (which returns `nil` on iOS 26 while `PHPickerViewController` is opening), and moved `UIPasteboard.general` reads off `MainActor` so SpringBoard's **Allow Paste** prompt no longer freezes the UI.
- **Android clipboard and multi-select**: replaced the blocking 5-second clipboard latch with nonblocking dispatch on the focused activity, derived TIFF decode bounds from the existing ask-conversion and chat-image constants, and removed the silent 10-item cap so platform pickers govern multi-select.

## Live device checks (iOS 26.5 Simulator and Android 15 emulator)

Both platforms were driven end to end in Release builds against an isolated Rust daemon, loopback Cloud Relay, and headless desktop app: attaching two photos (one pasted unchanged JPEG, one 12 MP EXIF-rotated JPEG) and a 2.89 MB PDF (`Attachment-Guide.pdf`) in a chat, then attaching a PNG to a file question and the same PDF to the reply note and checking exact bytes via `attn agent attachment`.

On iOS, tapping **Attach** opens the in-window action sheet over the chat composer:

![iOS chat attach sheet](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d51484da053d3775870bf96468597d10a35f1e6b13a5de442aa91df0ad25bbf6.png)

Once uploaded and brought, the two photo thumbnails and the PDF file chip sit together above the draft field:

![iOS chat ready with two photos and PDF](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f18083529fa96944543d0ff0213a1cea2675b6c54c39719d3e3d677d18157c0a.png)

Tapping a thumbnail opens the full-screen zoomable gallery from the local data URI:

![iOS chat gallery zoom](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0eba60020042aab927391c681fa6e5a4384bd55c9ee582f89fb93cb38eb28456.png)

After sending from iOS, the sent message displays the photos and brought file in the phone chat, and the headless desktop app renders the same sent picture:

![iOS chat sent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/afbe451737091301c844bc0d23da03ac8323d90fa701ab0aed6962821e6fc02e.png)

![Desktop rendering the picture sent from iOS](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0415ef478c92d19866b2ebb4a906bbd998199455e68168ecb57bc7c596e9b6a3.png)

In the iOS ask screen, the file question holds the pasted PNG thumbnail and the reply note holds the PDF chip:

![iOS ask ready with question PNG and note PDF](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1f534c2d06223d5fc626e193c2c11513cea896bac5637edbe94d8a24ef107653.png)

On Android (Release APK verified to carry no `CAMERA` permission), the same attach sheet, ready chat tray, gallery zoom, sent chat, ask screen, and desktop render behave identically:

![Android chat attach sheet](https://land-feed.caketroll.cloud/m/SolenesInc/attn/582735ebae9769ffa0f8a3659c792011bcd9643b29b69b6c77d594991e8e5889.png)

![Android chat ready with two photos and PDF](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9fcf801ab966dcce70d6cb6d62d1987820e1169154550ea66c3ebba5d484121a.png)

![Android chat gallery zoom](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d821e20c27e08f5438df186c956bed54387c6b27f1ab58abccdee1a5c7989d8e.png)

![Android chat sent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/aa253dfaa6f4130451d2f2a825580afc77a971c7e2836cdc4d049917e8a92eac.png)

![Android ask ready with question PNG and note PDF](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2a3ddc5936e9b500febda741cebcf0d4582a9d7670445ca7da95ead5047ac04b.png)

![Desktop rendering the picture sent from Android](https://land-feed.caketroll.cloud/m/SolenesInc/attn/eb6e1d5fb0391b78b2ef507ee34c32a273520b0f1c29e1424c85c6cc629697cc.png)

### Upload timing and memory (Release builds over loopback relay)

Measured from picker/paste action return to observed ready UI state (including driver automation overhead), sampling Android `dumpsys meminfo` total PSS and iOS `footprint` physical footprint:

| Fixture | iOS 26.5 time | iOS phys_footprint | Android 15 time | Android total PSS |
| --- | ---: | ---: | ---: | ---: |
| Baseline (paired idle) | — | 89 MB | — | 104.2 MiB |
| Normal photo (`normal.jpg`, 34,738 B) | 1.15 s | 91 MB | 2.42 s | 115.2 MiB |
| Large photo (12 MP EXIF-6 JPEG, 2.71 MB) | 1.11 s | 101 MB | 2.84 s | 120.4 MiB |
| Multi-MB PDF (`Attachment-Guide.pdf`, 2.89 MB) | 3.46 s | 112 MB | 4.37 s | 128.5 MiB |
