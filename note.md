## What changed

Fixes `TestEveryCommandStartsWithoutPayingForInitItNeverUses` (which regressed on `main` when `internal/attndoc` imported `github.com/yuin/goldmark` and `github.com/yuin/goldmark/extension`, adding 2,171 eager package-init allocations on every `attn` CLI command and agent hook start: 6,656 vs `maxPackageInitAllocs=4500`).

- Added `internal/attndoc/gfm_parser.go` building the GFM parser (tables with alignments & escaped pipes, task checkboxes, strikethrough, and linkify with lazy `sync.Once` regexps) directly on `github.com/yuin/goldmark/parser` and `github.com/yuin/goldmark/extension/ast`, eliminating both `github.com/yuin/goldmark` and `github.com/yuin/goldmark/extension` from `cmd/attnd`.
- Replaced package-level `sync.OnceValue` closures with zero-init `sync.Once` in `internal/attndoc`, bringing `github.com/victorarias/attn/internal/attndoc` init allocations to **0** and total `cmd/attnd` init allocations from **6,656 down to 4,485** (macOS arm64, under `maxPackageInitAllocs=4500`).
- Added `github.com/yuin/goldmark(/extension)?$` to `Makefile`'s `lint-go` dependency guard for `cmd/attnd`.
- Added `TestLazyGFMParserCoverage` covering table alignments, escaped pipes in code spans, strikethrough, task checkboxes, and URL/www/email linkification.

## Verification

- `./scripts/test-go.sh --packages -v -run TestEveryCommandStartsWithoutPayingForInitItNeverUses ./cmd/attnd` — **PASS** (`TOTAL 4485`, `internal/attndoc 0`)
- `./scripts/test-go.sh --packages -race ./internal/attndoc` — **PASS**
- `make lint-go` — **PASS**
