package pty

import (
	"github.com/victorarias/attn/internal/stepclock"
)

type TerminalTheme struct {
	Foreground  string
	Background  string
	Cursor      string
	ANSIPalette [16]string
}

const (
	KillDeadlineTimer stepclock.Name = "pty-kill-deadline"
)
