package bridge_test

import (
	"sync"

	"github.com/victorarias/attn/internal/ptybackend"
)

type terminalOutput struct {
	events chan ptybackend.OutputEvent
	done   chan struct{}
	once   sync.Once
}

func newTerminalOutput() *terminalOutput {
	return &terminalOutput{events: make(chan ptybackend.OutputEvent), done: make(chan struct{})}
}
func (s *terminalOutput) Events() <-chan ptybackend.OutputEvent { return s.events }
func (s *terminalOutput) Close() error                          { s.once.Do(func() { close(s.done) }); return nil }
func ack(s ptybackend.Stream)                                   { s.(interface{ Acknowledge() }).Acknowledge() }
