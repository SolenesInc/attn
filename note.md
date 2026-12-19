# Slice 5: Native phone A1 renderer for Seeds (`s-ym070g`)

## Summary
- Raised Home Gateway API additively from v25 to v26 (`internal/protocol/schema/home_gateway.tsp`, `internal/daemon/testdata/old_phones/api-26.jsonl`):
  - `HomeGatewaySeedDetail` adds optional `body_doc_json`, `body_doc_too_large_bytes`, and `body_doc_sha256`.
  - `HomeGatewaySeedBodyGet` adds optional `format` (`"markdown"` default / `"attndoc"`) so >65 KiB attn doc Seeds stream pinned by SHA-256 over Slice 0 chunking.
  - `HomeGatewaySeedBlockToggle` (`seed_block_toggle`) toggles `todo` blocks pinned to `body_doc_sha256`, commits atomically with SQLite `seed_bodies` CAS + coalescing, notifies live desktop Block OT sessions and watching phones, and returns the updated `body_doc_sha256` on `HomeGatewaySeedResult`.
- Preserved bidirectional version skew:
  - Older phones (`api < 26`) continue receiving derived GFM markdown in `body` (or chunked GFM on `api 25`) without A1 decode overhead.
  - New phones (`api 26`) render A1 natively via `mobile/app/src/AttnDoc.ts` with zero Markdown parsing of A1 bodies, while falling back to `Markdown.ts` for older homes, flag-off legacy seeds, and all seed log entries.
- Built `mobile/app/src/AttnDoc.ts` directly over `attn-phone-core/attndoc`:
  - Renders prose/headings/lists/marks, Notion/AFFiNE tables (column ratios, alignment, column/cell tints, ragged-row safety, horizontal `ScrollView`), callouts, interactive toggles, vertically stacked columns, interactive checklists with optimistic update + stale-SHA conflict guard, Mermaid diagrams without Markdown parsing, `@seed` chips respecting cross-profile fallback (D12), and non-destructive unknown-block placeholders.
- Added `WeakMap` memoization per `SeedDetail` and `GardenSeed[]` to avoid unbounded cache retention and repeated parsing on interactions.

## Verification
- `make check-home-gateway-compat`: passed (strictly additive diff vs `origin/main`).
- `make check-types`, `make lint-go`: passed.
- `./scripts/test-go.sh --packages -race -run "TestHomeGatewayAttnDoc|TestHomeGatewayStreamsOversized|TestHomeGatewaySeedBlockToggle|TestHomeGatewayShowsThePairedProfilesGarden|TestHomeGatewaySendsASeedsNewestLog|TestHomeGatewayTellsThePhone|TestAPhoneOfEveryHomeGatewayAPI|TestSeedAttnDoc" ./internal/daemon`: passed (including `api-1`..`api-26` old-phone recordings).
- `make check-mobile`: passed (12 test files / 188 tests, including 5 new `AttnDoc.play.test.ts` tests verifying zero Markdown parsing of A1 bodies).
