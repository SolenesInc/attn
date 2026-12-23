package attnx

import (
	"context"
	"errors"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/setting"
)

const openAI = "openai"

type provider struct {
	id, name, env, address string
	key                    *setting.Setting
}

var providers = []provider{
	{id: openAI, name: "OpenAI", env: "OPENAI_API_KEY", address: "OPENAI_BASE_URL", key: setting.AttnxOpenAIKey},
	{id: "anthropic", name: "Anthropic", env: "ANTHROPIC_API_KEY", address: "ANTHROPIC_BASE_URL", key: setting.AttnxAnthropicKey},
}

func (p provider) needs(a account) string {
	if p.id == openAI && a.ended() {
		return signInEnded + ": sign in again in Settings → Chat, or sign out there to use the API key in " + p.key.Key
	}
	if p.id == openAI {
		return p.name + " needs a sign-in with ChatGPT, in Settings → Chat, or an API key in " + p.key.Key
	}
	return p.name + " needs an API key in " + p.key.Key
}

func (p provider) answers(a account, hasKey bool) bool {
	if p.id == openAI && a.ChatGPT != nil {
		return a.signedIn()
	}
	return hasKey
}

func providerOf(model string) (provider, bool) {
	ref, _ := refOf(model)
	i := slices.IndexFunc(providers, func(p provider) bool { return p.id == ref.Provider })
	if i < 0 {
		return provider{}, false
	}
	return providers[i], true
}

func errCannotAnswer(a account, of ...provider) error {
	needs := make([]string, len(of))
	for i, p := range of {
		needs[i] = p.needs(a)
	}
	return errors.New(strings.Join(needs, "; "))
}

func (h *Harness) startsOn(p provider, a account) bool {
	return h.host.Setting(p.key) != "" || p.id == openAI && a.ChatGPT != nil
}

func (h *Harness) answers(p provider, a account) bool {
	return p.answers(a, h.host.Setting(p.key) != "")
}

func (h *Harness) keys(ctx context.Context, model string) (env, of []string, err error) {
	a, err := h.account(ctx, true)
	if err != nil {
		return nil, nil, err
	}
	for _, p := range providers {
		key, err := h.host.Secret(ctx, p.key)
		if err != nil {
			return nil, nil, err
		}
		if key != "" {
			env = append(env, p.env+"="+key)
		}
		if p.answers(a, key != "") {
			of = append(of, p.id)
		}
	}
	if p, known := providerOf(model); known && !slices.Contains(of, p.id) {
		return nil, nil, errCannotAnswer(a, p)
	}
	if len(of) == 0 {
		return nil, nil, errCannotAnswer(a, providers...)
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
