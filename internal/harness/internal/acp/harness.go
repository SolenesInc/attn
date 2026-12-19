package acp

import (
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
)

type Harness struct {
	*chat.Harness
	def      chatdef.Definition
	host     harness.Host
	terminal harness.Adapter

	accounts accounts
	installs installs
}

func New(def chatdef.Definition, terminal harness.Adapter, host harness.Host, deps chat.Deps) harness.ChatAdapter {
	return newHarness(def, terminal, host, deps)
}

func newHarness(def chatdef.Definition, terminal harness.Adapter, host harness.Host, deps chat.Deps) *Harness {
	h := &Harness{def: def, host: host, terminal: terminal}
	h.Harness = chat.New(def, host, deps, h.mapper)
	return h
}

func (h *Harness) mapper(c *chat.Chat) chat.Mapper {
	return &handler{harness: h, c: c, calls: map[string]chatlog.Call{}}
}
