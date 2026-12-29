Assistant replies in phone chats now render Mermaid diagrams and local raster images inline, matching desktop and ask screens. Tapping a diagram or image opens it full screen in the existing zoom viewer, including animated GIF playback and frame stepping.

Mermaid diagrams used to stay as raw code blocks in phone chats for two reasons: the chat screen never reported its diagrams to the shared app state, and the hidden Mermaid renderer was unmounted whenever a phone showed a full-screen session. Settled assistant replies now pass their already-parsed Mermaid blocks straight to the shared renderer (`Owner`), which renders them one at a time without re-parsing the message text, and the hidden renderer stays mounted on narrow-screen chats.

Local raster images (`![alt](path)` for PNG, JPEG, GIF, WebP, BMP, and TIFF) load lazily only when a settled assistant message is visible on screen, using the existing home file transfer (`file_open`) scoped to that session and message entry. Each transfer stops as soon as the file saves, fails, or is classified by the home as not a phone-displayable picture (such as TIFF or >48 MP PNGs), avoiding full downloads of unusable files. Images display inline from their saved `file://` path and keep separate state per message even when two replies name the same relative path.

Tapping an inline image reads the saved bytes on demand into `data:` URLs for the gallery viewer. That keeps the gallery web view locked to `img-src data:` and preserves GIF frame controls without holding base64 copies in chat history. Remote `http(s)://` URLs, non-raster links (such as `.svg`), and homes older than API 36 remain clickable links; `data:` image URLs tell the user to open them on their computer.

How Mermaid blocks and local markdown images move from a settled assistant message to inline display and full-screen zoom:

```mermaid
flowchart LR
  Reply["Settled assistant reply"] --> Mermaid["Pre-parsed Mermaid blocks"]
  Reply --> LocalImg["Visible local raster image"]
  Reply --> Other["Remote URL / non-raster / API < 36"]

  Mermaid --> Owner["Shared Owner + DiagramRenderers"]
  Owner --> InlineDiag["Inline SVG"]
  InlineDiag -->|tap| Zoom["ZoomView"]

  LocalImg -->|onMount| OpenFile["Phone.openFile (shownBy session + entry)"]
  OpenFile -->|"Receiving (kind != picture)"| DesktopOnly["Abort transfer, desktop-only notice"]
  OpenFile -->|Saved| SavedFile["Inline Image (file:// URI)"]
  OpenFile -->|Failed| Retry["Error + manual Try again (auto on reconnect if non-refused)"]
  SavedFile -->|tap| ReadBytes["Phone.readFileBytes -> data: URLs"]
  ReadBytes --> Zoom

  Other --> Link["Clickable link"]
```

No simulator screenshots are attached here because this change was built and verified on a Linux host without an iOS Simulator or Android emulator; phone UI captures can be added afterward with `land evidence`.
