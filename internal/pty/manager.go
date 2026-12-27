package pty

import (
	"errors"
	"time"
)

const (
	// fish, zsh and bash took at most 0.59 s over 10,330 captures at load up to 61 on a Mac and a 16-core Linux box (2026-11-07). Full test suites have stalled a capture past 2 s.
	ShellEnvTimeout = 10 * time.Second
)

var ErrSessionNotFound = errors.New("session not found")

var ErrInputQueueFull = errors.New("input queue full")

type ViewportSnapshot struct {
	Payload []byte
	Text    string
	HasText bool
	Cols    uint16
	Rows    uint16
}

type ScreenSnapshotInfo struct {
	LastSeq uint32
	Cols    uint16
	Rows    uint16
	Running bool
	Screen  *ViewportSnapshot
}
