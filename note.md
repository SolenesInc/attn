# Slice 1 (`s-3cmvjf`): Experimental `attn_docs_enabled`, Shape A1 codecs, GFM bridge, and `.attndoc` plumbing

Implements Slice 1 of plot `s-vyq4pd` (`attn docs` for Seeds, Launcher notes, and native phone rendering), landing behind experimental `feature("attn_docs_enabled")` (off by default).

## Summary of changes
- **Feature flag:** Registers `AttnDocsEnabled = feature("attn_docs_enabled", ..., Stage: Experimental, Since: "2026-12-18")` in `internal/setting/settings.go` and regenerates `cli/protocol/src/go_values.rs`.
- **Canonical Shape A1 package (`internal/attndoc`) & shared golden corpus (`internal/attndoc/testdata/golden`):**
  - Shape A1 model (`Doc`, `Page`, `Block`, `Run`, `Mark`, verbatim unknown preservation maps), `Title`, `PlainText`, `DocLinks`.
  - Strict & tolerant parsers (`ParseStrict`, `ParseTolerant`) detecting git conflict markers, invalid JSON, and unsupported versions (with raw-text fallback) and deterministically repairing missing/duplicate block IDs in pre-order without dropping blocks.
  - Canonical RFC 8259 JSON printer (`MarshalCanonical`) with sorted keys, literal UTF-8 (including U+2028/U+2029), no HTML escaping, and every `Block` at every nesting depth on its own 2-space-indented line.
  - Comment-free GFM import/export (`ImportMarkdown`, `ExportMarkdown`) supporting CommonMark escapes/HTML entities, column-width ordered list indentation, mixed bullet/task lists, hard line breaks, multi-line HTML blocks, tables with `td` child blocks, GitHub callout alerts, and `raw_md` fallback.
  - UTF-8 / UTF-16 offset bridge (`UTF8ToUTF16Offset`, `UTF16ToUTF8Offset`).
- **Cross-language codecs:** Hand-written unknown-preserving Shape A1 codecs + offset bridges in Rust (`native/crates/attn-app/src/attndoc`) and TypeScript (`mobile/core/src/attndoc`), verified byte-for-byte against the shared golden corpus (`full.attndoc`, `unknowns.attndoc`, `duplicate_ids.attndoc`, `malformed_json.attndoc`, `conflict_markers.attndoc`, `unsupported_version.attndoc`, `offsets.json`, `parity_cases.json`).
- **F3 `.attndoc` plumbing with flag-off safety:** Accepts `.attndoc` across notebook layout/store/backlinks, daemon (`doc_backing.go`, `livedoc.go`, `tilecontent.go`, `seed_files.go`, `daemon.go` `handleFilesEdited`), CLI hooks & `internal/tooldetect`, and native app (`file_kind.rs`, `notebook/{model,io,view,mod}.rs`, `markdown/links.rs`, `launcher/note.rs`, `opener/mod.rs`), surfacing non-blocking repair/raw-fallback notices when opening malformed/conflicted/duplicate-ID `.attndoc` files even with `attn_docs_enabled` off.
- **Note on `docs/internal/glossary.md`:** Deferred for explicit line-by-line user approval per `.agents/skills/glossary/SKILL.md`.

## Local verification
- `./scripts/test-go.sh --packages -v -race -count=1 -run TestAttnDocPlumbingWorksAcrossF3SitesWithFlagOff ./internal/daemon` — PASS (2.16s)
- `./scripts/test-go.sh --packages -v -race -count=1 ./internal/attndoc ./internal/notebook ./internal/tooldetect ./internal/setting` — PASS
- `cd cli && cargo test -p attn hooks::detect` & `cargo check --locked --workspace --all-targets` — PASS
- `cd native && cargo test -p attn-app --lib attndoc::tests && cargo test -p attn-app --test wire attndoc_opens && cargo test -p attn-app --test wire opener:: && cargo test -p attn-app --test wire notebook::` — PASS (104/104 notebook wire, 10/10 opener wire)
- `make check-native`, `make check-mobile` (134/134 core + 183/183 app), `make lint-go`, `make lint-harness`, `make check-types` — ALL PASS
- Pre-landing `verify-tests`, `verify-harness`, and adversarial code review completed; all 9 confirmed P1 findings fixed and re-verified.
