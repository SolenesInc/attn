package streamjson

import (
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harnesshost"
)

type Harness struct {
	*chat.Harness
	def  chatdef.Definition
	host harness.Host
}

func New(def chatdef.Definition, host harness.Host, deps chat.Deps) *Harness {
	def.Close = &harnesshost.Finish{Grace: claudesdk.CloseGrace, Kill: claudesdk.KillAfter}
	h := &Harness{def: def, host: host}
	h.Harness = chat.New(def, host, deps, h.mapper)
	return h
}

func (h *Harness) mapper(c *chat.Chat) chat.Mapper { return &mapper{h: h, c: c} }
