package attnx

import (
	"context"
	"encoding/json"
	"fmt"
	"slices"
	"sync"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

type Harness struct {
	*chat.Harness
	def  chatdef.Definition
	host harness.Host

	program  *chat.Program
	releases releases

	mu    sync.Mutex
	known *account
}

func New(def chatdef.Definition, _ harness.Adapter, host harness.Host, deps chat.Deps) harness.ChatAdapter {
	h := &Harness{def: def, host: host}
	h.Harness = chat.New(def, host, deps, h.mapper)
	h.program = chat.NewProgram(def, host, h.releases.newest)
	return h
}

func (h *Harness) mapper(c *chat.Chat) chat.Mapper { return &mapper{h: h, c: c} }

func (h *Harness) executable() (string, error) {
	return h.host.Executable(h.def.ID(), harness.Chat, h.def.Executable, "")
}

func (h *Harness) Health(ctx context.Context) harness.Health {
	health := h.Harness.Health(ctx)
	if health.Installation != harness.Installed || !h.Enabled() {
		return health
	}
	a, err := h.account(ctx, false)
	switch {
	case err != nil:
		health.Reason = err.Error()
	case !slices.ContainsFunc(providers, func(p provider) bool { return h.answers(p, a) }):
		health.Reason = errCannotAnswer(a, providers...).Error()
	}
	return health
}

func (h *Harness) SettingChanged(key string) {
	h.Harness.SettingChanged(key)
	if key == setting.ChatExecutable.For(h.def.ID()).Key {
		h.mu.Lock()
		h.known = nil
		h.mu.Unlock()
	}
	if slices.ContainsFunc(providers, func(p provider) bool { return p.key.Key == key }) {
		h.host.InvalidateModels(h.def.ID(), harness.Chat, "")
	}
}

func (h *Harness) Models(ctx context.Context, _ string, _ bool) (harness.Models, error) {
	executable, err := h.executable()
	if err != nil {
		return harness.Models{}, err
	}
	out, err := h.host.RunBinary(ctx, executable, "models")
	if err != nil {
		return harness.Models{}, err
	}
	var offers []offer
	if err := json.Unmarshal(out, &offers); err != nil {
		return harness.Models{}, fmt.Errorf("read the models of %s: %w", executable, err)
	}
	a, err := h.account(ctx, true)
	if err != nil {
		return harness.Models{}, err
	}
	first := max(0, slices.IndexFunc(offers, func(o offer) bool {
		p, known := providerOf(o.ref().String())
		return known && h.startsOn(p, a)
	}))
	models := harness.Models{List: make([]protocol.HarnessModel, 0, len(offers)), Detail: "The models attnx knows, with those of your ChatGPT account when you are signed in. Which of them an API key may use, its provider says when a chat asks one."}
	for i, o := range offers {
		id := o.ref().String()
		model := protocol.HarnessModel{
			Harness:       h.def.ID(),
			Provider:      o.Provider,
			ID:            id,
			Family:        protocol.Ptr(id),
			Name:          o.Name,
			EffortSupport: protocol.ModelCapabilitySupportUnsupported,
			EffortLevels:  append([]string{}, o.Efforts...),
			Access:        protocol.ModelCapabilitySupportUnknown,
			OneShot:       protocol.ModelCapabilitySupportUnsupported,
		}
		if i == first {
			model.Default = protocol.Ptr(true)
		}
		if len(o.Efforts) > 0 {
			model.EffortSupport = protocol.ModelCapabilitySupportSupported
		}
		models.List = append(models.List, model)
	}
	return models, nil
}
