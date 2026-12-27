package pty

type TextBlock struct {
	ID       uint64  `json:"id"`
	Command  *string `json:"command,omitempty"`
	ExitCode *int32  `json:"exit_code,omitempty"`
	Output   string  `json:"output"`
}

type ReadTextInfo struct {
	Text            string     `json:"text"`
	Block           *TextBlock `json:"block,omitempty"`
	PromptExpected  bool       `json:"prompt_expected"`
	IntegrationSeen bool       `json:"integration_seen"`
	AtPrompt        bool       `json:"at_prompt"`
	LastBlockID     uint64     `json:"last_block_id"`
	PromptBlockID   uint64     `json:"prompt_block_id"`
	LastLineID      uint64     `json:"last_line_id"`
	Prompts         uint64     `json:"prompts"`
}

type WaitBlockParams struct {
	AfterBlockID      *uint64 `json:"after_block_id,omitempty"`
	PastPromptBlockID *uint64 `json:"past_prompt_block_id,omitempty"`
	Until             string  `json:"until"`
	FirstPrompt       bool    `json:"first_prompt,omitempty"`
	AfterLineID       uint64  `json:"after_line_id,omitempty"`
	PastPrompts       uint64  `json:"past_prompts,omitempty"`
	TailLines         int     `json:"tail_lines,omitempty"`
}

type WaitBlockResult struct {
	Block    *TextBlock `json:"block,omitempty"`
	Line     *TextLine  `json:"line,omitempty"`
	Refused  bool       `json:"refused,omitempty"`
	Exited   bool       `json:"exited,omitempty"`
	ExitCode *int       `json:"exit_code,omitempty"`
}

type TextLine struct {
	ID         uint64  `json:"id"`
	ExitCode   *int32  `json:"exit_code,omitempty"`
	DurationMs uint64  `json:"duration_ms"`
	Output     *string `json:"output,omitempty"`
}
