# viewlang

- `catalog/catalog.go` is the single definition of parts, data sets, store types, store commands, formats, and view commands. The checker and `cmd/viewgen` read only this catalog (`make generate-types`).
- The files under `testdata/v<N>` are views that later versions of attn must read with the same meaning. Reword a fixture's `.md` only when its meaning stays the same. Any change of meaning raises `catalog.Language` and ships a rewriter from the old form.
- The app's wire test `native/crates/attn-app/tests/wire/views.rs` reads `every-static-part.json`, `commands.json`, and `question.json` and references parts by index and line. Update that test when changing those fixtures.
