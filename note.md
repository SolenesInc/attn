## What changed

Follow-up polish addressing `review-main` passes 117, 125, and 135 recorded on `s-vyq4pd`:

1. **YAML frontmatter & adjacent inline mark export (`internal/attndoc/markdown.go`, `slices.go`, `agent_edit.go`):**
   - Peel leading YAML frontmatter into `Doc.Extra["frontmatter"]` (verifying YAML key structure so leading horizontal rules `---\n\n# Heading\n\n---` are not misclassified) and prepend it verbatim on `ExportMarkdown` and `ExportWithSlices`.
   - Merge adjacent inline runs sharing outer marks (`link`, `strike`, `bold`, `italic`) by longest contiguous span and keep emphasis/strike delimiters off whitespace edges, so inputs like `**bold \`code\`**` and `~~old \`code\`~~` round-trip cleanly without stray markers. Align `replaceRunsMarkdownSpan` with the merged run groups.
2. **Block OT TP1 convergence & cross-language validation parity (`internal/attndoc/ops.go`, `native/crates/attn-app/src/attndoc/ot.rs`, `mobile/core/src/attndoc/ot.ts`, `block_ot_vectors.json`):**
   - Record move origin (`from_parent_id`, `from_index`) on committed `move` ops across Go, Rust, and TS so concurrent `delete(container)` vs `move(block -> container)` evacuates the moved block back to its exact origin before deleting the container, preserving the block and converging identically under both TP1 orders.
   - Enforce deterministic LWW TP1 convergence for concurrent same-key `set_attr` and same-block `move`, drop ops targeting `join` sources, and align hostile-op and duplicate-ID `replace` validation across Go, Rust, and TS.
3. **Context-dependent source-keep boundary guards (`internal/attndoc/source_keep.go`):**
   - Keep a raw markdown slice only when it parses to the same blocks with `"\n\ny"` appended and, when indented, with `"- x\n\n"` prepended, preventing unterminated code fences or indented code blocks from swallowing/merging adjacent blocks after edits.

## Verification

- `./scripts/test-go.sh --packages -race -v ./internal/attndoc` — passed (including 5 new shared golden OT TP1 vectors + rejected duplicate-ID replace vector, frontmatter/mark export tests, and source-keep boundary tests)
- `./scripts/test-go.sh --packages -race -run "TestAttnDoc|TestGardenAttnDoc" ./internal/daemon` — passed
- `cd native && cargo test -p attn-app --lib attndoc && cargo test -p attn-app --test wire -- notebook::attndoc notebook::new_note garden::attndoc` — 4/4 lib + 36/36 wire passed
- `make lint-go`, `make check-native`, `make check-mobile` (136/136 `mobile/core` + 188/188 `mobile/app`) — all passed
