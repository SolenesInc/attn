# attn's own MCP server

attn serves `/mcp` with this package instead of
`github.com/modelcontextprotocol/go-sdk`, to keep resource costs down. Every
`attnd` start paid for the SDK, and so did every CLI command and agent hook.
Measured on Linux on 2026-11-21, against `de51fea3e`, which served `/mcp` with
the SDK v1.8.0:

| `attnd` | With the SDK | With this package |
| --- | --- | --- |
| Binary | 57,085,160 B | 54,725,152 B |
| Package init allocations, `attnd version` | 5,074 | 4,175 |
| Resident memory at exit, transparent huge pages off | 33.1 MB | 28.3 MB |

The SDK's `mcp` package imports `encoding/gob`, its OAuth packages and
`github.com/google/jsonschema-go`, and the SDK has no narrower package. `/mcp`
needs a small part of MCP, so this package serves only that part.

## External client quirks

- Claude Code opens with `server/discover` (protocol 2026-07-28). Returning
  `-32601` makes it fall back to `initialize`. Codex and `@earendil-works/pi-mcp`
  start with `initialize`.
- `Schema` validates only the JSON Schema keywords `cmd/cligen` writes into tool
  input schemas. When `cmd/cligen` writes a new keyword, add it to `Schema` and
  to the generator in `schema_test.go`.

## Agree a departure with the user first

Before you keep state between requests, hold a stream open, serve another
method or add a dependency here, agree the change with the user. Bring the
requirement it serves and what it costs at start, measured as
[Performance testing](../../docs/internal/perf-testing.md) describes.
