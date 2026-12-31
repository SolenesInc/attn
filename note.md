Remote document reads over the outpost bridge now classify missing files with a typed `TileDocument.not_found` boolean instead of matching error text, fixing a race where a file deleted between `stat` and `allowed_document_read` surfaced as an unclassified error instead of `not_found`. Also corrected the stale projection waiver reason in `asks/src/drafts.rs::push_draft` so it states honestly why `project_draft` runs directly.

### How remote missing-file classification changed

Previously, `DocBacking::Remote::read_bytes` inspected error strings via `is_tile_doc_not_found` for `"file not found:"` or `"no such file or directory"`. When a remote file existed at `fs.metadata` and disappeared before `allowed_document_read` opened it, `attn_documents::files::Error::NoFile` formatted as `"there is no file at <path> on <machine>"`, missing both substrings and bubbling up as an unclassified failure.

```mermaid
sequenceDiagram
    participant Home as Home (DocBacking::Remote)
    participant Outpost as Outpost (read_tile_document)
    Home->>Outpost: TileDocumentReadMessage
    alt Missing at stat or open (ErrorKind::NotFound)
        Outpost-->>Home: TileDocument { not_found: true, error }
        Home-->>Home: Ok(None) -> not_found refusal
    else Deleted between stat and open (held::Error::NoFile, !irregular)
        Outpost-->>Home: TileDocument { not_found: true, error: "there is no file at ..." }
        Home-->>Home: Ok(None) -> not_found refusal
    else Irregular, refused profile/data dir, permission, or too large
        Outpost-->>Home: Err(...) or TileDocument { not_found: None, error }
        Home-->>Home: Err(...) -> real error preserved
    end
```

### Other changes

- Added `not_found?: boolean` to `TileDocument` in `internal/protocol/schema/main.tsp` and regenerated Go and Rust protocol types (`make generate-types`).
- Deleted `is_tile_doc_not_found` from `rust/attnd/base/src/documents/doc_backing.rs`; no caller falls back to error text.
- Updated all other `TileDocumentReadMessage` callers (`open_markdown_tile`, `tile_document_read`, `read_held_tile_document`, `read_surface_file`) to format missing-file errors through a shared `tile_document_read_error` helper next to `tile_document_error`, preserving the `<outpost>: ` prefix for remote hosts.
- Updated the `#[expect(clippy::disallowed_methods)]` reason on `Daemon::push_draft` in `rust/attnd/asks/src/drafts.rs` to reflect that `project_draft` runs directly rather than via a desktop-only projection so phone-only drafts still sync when no desktop app is open.
