package attnx

import (
	"context"
	"fmt"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/setting"
)

type provider struct {
	id, name, env, address string
	key                    *setting.Setting
}

var providers = []provider{
	{id: "openai", name: "OpenAI", env: "OPENAI_API_KEY", address: "OPENAI_BASE_URL", key: setting.AttnxOpenAIKey},
	{id: "anthropic", name: "Anthropic", env: "ANTHROPIC_API_KEY", address: "ANTHROPIC_BASE_URL", key: setting.AttnxAnthropicKey},
}

func providerOf(model string) (provider, bool) {
	ref, _ := refOf(model)
	i := slices.IndexFunc(providers, func(p provider) bool { return p.id == ref.Provider })
	if i < 0 {
		return provider{}, false
	}
	return providers[i], true
}

func errNoKey(of ...provider) error {
	var names, keys []string
	for _, p := range of {
		names, keys = append(names, p.name), append(keys, p.key.Key)
	}
	return fmt.Errorf("it needs an API key of %s: set %s", strings.Join(names, " or "), strings.Join(keys, " or "))
}

func (h *Harness) hasKey(p provider) bool { return h.host.Setting(p.key) != "" }

func (h *Harness) keys(ctx context.Context, model string) (env, of []string, err error) {
	for _, p := range providers {
		key, err := h.host.Secret(ctx, p.key)
		if err != nil {
			return nil, nil, err
		}
		if key != "" {
			env, of = append(env, p.env+"="+key), append(of, p.id)
		}
	}
	if p, known := providerOf(model); known && !slices.Contains(of, p.id) {
		return nil, nil, errNoKey(p)
	}
	if len(of) == 0 {
		return nil, nil, errNoKey(providers...)
	}
	return env, of, nil
}

func onlyFromAttn() []string {
	own := []string{mcpServersEnv}
	for _, p := range providers {
		own = append(own, p.env, p.address)
	}
	return own
}
