// Package marks holds the official marks that more than one harness draws: the Claude mark for Claude Code and Sigma's claude provider, the Codex mark for Codex in a terminal and in a chat, and the marks of Sigma's other providers.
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

var (
	Claude      = harness.Logo{View: 257, Body: claude}
	OpenAI      = harness.Logo{View: 411, Body: openai}
	Antigravity = harness.Logo{View: 24, Body: antigravity}
	Codex       = harness.Logo{View: 24, Body: codex}
)
