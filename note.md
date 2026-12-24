attn now has a Rust version of its Claude Code SDK: the code that starts Claude Code, talks to it over its input and output, and reads its saved transcripts. Nothing that ships uses it. The running daemon, the app and the packages still run the Go version.

The point is that the Rust daemon being built later has this ready. The two versions are held together by the same recordings of Anthropic's own SDK, so CI runs each recording against the Go code and, on Linux and macOS, against the Rust code.

```mermaid
flowchart LR
  rec["Recordings of Anthropic's SDK"] --> go["Go SDK (ships)"]
  rec --> rust["Rust SDK (not used yet)"]
  go -. "expected values" .-> rust
```

One behavior differs on purpose. In Go, a line that Claude Code writes in the instant between starting a session and sending its first prompt can end the session and lose the prompt. The Rust version sends the prompt before it reads that line, as Anthropic's SDK does. The Go side is unchanged here.

The small package that installs attn's Claude mod is converted too. The approval judge is the Rust judge attn already ships.
