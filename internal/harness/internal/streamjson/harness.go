package streamjson

import (
	"context"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/harnesshost"
)

type Harness struct {
	*chat.Harness
	def  chatdef.Definition
	host harness.Host
	cli  claude.CLI
}

func New(def chatdef.Definition, _ harness.Adapter, host harness.Host, deps chat.Deps) harness.ChatAdapter {
	return NewHarness(def, host, deps)
}

func NewHarness(def chatdef.Definition, host harness.Host, deps chat.Deps) *Harness {
	def.Close = &harnesshost.Finish{Grace: claudesdk.CloseGrace, Kill: claudesdk.KillAfter}
	h := &Harness{def: def, host: host, cli: claude.NewCLI(host)}
	h.Harness = chat.New(def, host, deps, h.mapper)
	return h
}

func (h *Harness) mapper(c *chat.Chat) chat.Mapper { return &mapper{h: h, c: c} }

func (h *Harness) Health(ctx context.Context) harness.Health {
	health := h.Harness.Health(ctx)
	if found, ok := h.cli.Found(health.Executable); ok && health.Installation == harness.Installed {
		health.Reason = found.Health()
	}
	return health
}

func (h *Harness) Models(ctx context.Context, _ string, _ bool) (harness.Models, error) {
	executable, err := h.executable()
	if err != nil {
		return harness.Models{}, err
	}
	return h.cli.Models(ctx, executable)
}

func (h *Harness) executable() (string, error) {
	return h.host.Executable(h.def.ID(), harness.Chat, h.def.Executable, "")
}
