The phone core library can now upload photos and files to a home daemon over Home Gateway API 54, bring non-image files to a chat's host, and track pending uploads in chat and ask drafts without letting incomplete transfers leak into synced drafts or saved copies.

This is the second slice of phone attachments (following Home Gateway API 54 on the daemon). The phone app UI does not wire these calls yet; the upcoming phone UI slice will connect the native pickers and composer/ask screens to them while keeping the existing app compatible at this landing.

## Chunked resumable uploads and safe bring cleanup

Uploads stream in 192 KiB chunks using `uploadAttachment` over `attachment_put` (respecting the 50 MiB file cap and 20 MiB chat picture cap before reading a byte), advance from the home's reported `next_offset`, honor cancellation through an `AbortSignal`, and recover cleanly after a dropped connection. When a connection drops mid-transfer or right after the final chunk, replaying from offset zero lets the home skip bytes it already wrote or return the finalized size, media type, and picture dimensions immediately.

For non-image chat files, `bringChatFile` asks the home to place the uploaded file in the chat host's brought-files cache and attempts `discardAttachment` only after the path comes back. A cleanup failure never fails the bring, while a transfer failure or dropped reply leaves the home upload intact so a retry reuses the same attachment ID without re-uploading.

The sequence below shows how a chat file upload recovers from a dropped bring reply before cleaning up the temporary home upload.

```mermaid
sequenceDiagram
    participant Core as mobile/core (uploads.ts)
    participant Home as Home Daemon (API 54)
    Core->>Home: attachment_put (192 KiB chunks)
    Home-->>Core: attachment_put_result (next_offset, finalized metadata)
    Core->>Home: chat_file_bring (session_id, attachment_id)
    Note over Core,Home: Reply lost on disconnect; upload stays ready on home
    Core->>Home: chat_file_bring (retry same attachment_id)
    Home-->>Core: chat_file_bring_result (cached brought path)
    Core->>Home: attachment_discard (attachment_id)
    Home-->>Core: attachment_discard_result (errors ignored)
```

## Chat and ask draft models

In chat drafts, ready brought files serialize into the draft's Markdown as backticked brought-file paths (`wordsWithFiles`, `withBroughtFile`, `withoutBroughtFile`) parsed through CommonMark (`broughtFilesIn` in `files.ts`), so desktop and phone drafts stay in lockstep. Extracting attached files (`extractChatFiles`) separates a trailing file-chip block from user prose while leaving desktop inline brought paths and code blocks untouched. Pending picture and file uploads stay outside persisted `DraftCopy` words and block sending (`chatDraftSendable`) until every item finishes.

In ask drafts, `AskAttachment` models uploading, ready, and failed attachments on both `file` questions and reply notes. `draftAnswers` and `draftNoteAttachments` emit only ready attachment IDs for active questions, `draftSendable` blocks submission while any active attachment is uploading or failed while ignoring hidden conditional file questions, and `draftDismisses` prevents dismissing a tell once a file is attached to its note.
