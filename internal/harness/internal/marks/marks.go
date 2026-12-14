// Package marks holds the official marks that more than one harness draws: the Claude and Codex marks, each drawn in a terminal and in a chat, the marks of the providers harnesses answer through, and attn's own Chat mark for the launcher's Chat entry.
package marks

import (
	_ "embed"

	"github.com/victorarias/attn/internal/harness"
)

//go:embed claude.svg
var claude string

//go:embed openai.svg
var openai string

//go:embed antigravity.svg
var antigravity string

//go:embed codex.svg
var codex string

//go:embed chat.svg
var chat string

var (
	Claude      = harness.Logo{View: 257, Body: claude}
	OpenAI      = harness.Logo{View: 411, Body: openai}
	Antigravity = harness.Logo{View: 24, Body: antigravity}
	Codex       = harness.Logo{View: 24, Body: codex}
	Chat        = harness.Logo{View: 24, Body: chat}
)
