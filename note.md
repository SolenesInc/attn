Phones can now upload photos and files for chats and asks over Home Gateway api 54, and chats accept PNG, JPEG, WebP, and GIF pictures instead of PNG alone.

Previously, chat pictures had to be PNG, and the phone gateway only supported uploads for Quick Captures. Large phone photos cannot cheaply be converted to PNG, and attaching files to chats or asks needed owner-scoped uploads that survive brief phone or outpost disconnects.

When a phone attaches a raster image to a chat, the home verifies its format and reads its EXIF-oriented dimensions without reading the whole file. Sending the message marks those chat pictures committed under the attachment lock before delivery crosses to a home or outpost chat. Sent pictures stay readable and reusable on desktop and phone (and are downscaled with EXIF rotation applied when larger than 1 MiB or 2880×1800), while `attachment_discard` and `chat_file_bring` refuse them until the chat closes.

Non-image chat files (such as PDFs or SVGs, up to 50 MiB) upload to the home first and move to the chat's host through `chat_file_bring`. That separation keeps an outpost outage from forcing the phone to re-upload the file, and keeps the temporary home upload available for idempotent retries after a lost reply until the phone discards it, a one-hour fallback timer fires, or the chat closes.

For asks, the phone uploads files up to 50 MiB scoped to an open ask, and passes their IDs on `ask_answer` for file questions and reply notes. Unsent ask uploads expire after one hour; answered ask attachments commit atomically with the answer so the agent reads them via `attn agent attachment`.

How phone uploads flow for a chat picture versus a non-image file on a home or outpost chat:

```mermaid
sequenceDiagram
    participant Phone
    participant Home as Home daemon
    participant Host as Chat host (home or outpost)

    Note over Phone,Host: Chat picture (PNG, JPEG, WebP, GIF <= 20 MiB)
    Phone->>Home: attachment_put (chunked, owner=chat)
    Home-->>Phone: attachment_put_result (next_offset, media_type, width, height)
    Phone->>Home: submit_prompt (pictures=[id])
    Home->>Home: Lock & mark picture committed
    Home->>Host: place_delivery (bytes + EXIF-oriented dimensions)
    Phone-->>Home: attachment_discard(id) refused (already sent)

    Note over Phone,Host: Non-image chat file (PDF, SVG, etc. <= 50 MiB)
    Phone->>Home: attachment_put (chunked, owner=chat)
    Home-->>Phone: attachment_put_result (next_offset, bytes, media_type)
    Phone->>Home: chat_file_bring (session_id, id)
    Home->>Host: bring_file_to_host -> file cache
    Home->>Home: Arm 1-hour fallback cleanup
    Home-->>Phone: chat_file_bring_result (path)
    Phone->>Home: attachment_discard(id) (removes temp home upload; cached file stays)
```

Boundary and next slices: this landing adds only the daemon, Home Gateway api 54 contract, and generated client types. Wiring the mobile upload client (`mobile/core`), native iOS/Android pickers, and phone composer/ask UI lands in the follow-up slices of the same plot.
