# viewlang

- `catalog/catalog.go` defines the view language's parts (with their arguments, slots, keys, and reports), data sets, store types, store commands, formats, and view commands. The checker and `cmd/viewgen` read only this catalog. `make generate-types` runs `cmd/viewgen` to generate the wire types (`internal/protocol/schema/view.tsp`), the agent reference (`internal/viewlang/reference.md`, which `view_guide` serves), and the app's table of parts (`cli/protocol/src/view_parts.rs`).
- `catalog` imports nothing from attn, so `cmd/viewgen` still builds when `internal/protocol` does not.
- Each part's entry names its example in `testdata/v<Language>/views`. The reference shows that example, and the corpus test checks it. `catalog/reference.go` renders the reference. `view_guide` serves it from `reference.go`, which embeds the examples. When `Language` rises, copy the folder to `v<N>` and point both the `viewgen` line of `generate-types` and the embed in `reference.go` at the new folder.
- The files under `testdata/v<N>` are views that later versions of attn must read with the same meaning. Reword a fixture's `.md` only when its meaning stays the same. Any change of meaning raises `Language` and ships a rewriter from the old form.
- `go test ./internal/viewlang -update` rewrites each fixture's expected output. Read the diff before committing.
- The app's wire test `native/crates/attn-app/tests/wire/views.rs` reads `every-static-part.json`, `commands.json`, and `question.json` and references parts by index and line. Update that test when changing those fixtures.
