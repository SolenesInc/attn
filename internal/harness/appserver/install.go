package appserver

import (
	"context"
	"fmt"

	"github.com/victorarias/attn/internal/protocol"
)

type installState struct {
	Provider string                    `json:"provider"`
	Install  string                    `json:"install"`
	Phase    protocol.ChatInstallPhase `json:"phase"`
	Message  string                    `json:"message"`
}

func (s installState) provider() string { return s.Provider }

func (s installState) ended() bool {
	return s.Phase != protocol.ChatInstallPhaseDownloading && s.Phase != protocol.ChatInstallPhaseVerifying
}

// ChatInstall installs provider's program, or joins the install already running for it, or with cancel cancels that
// install, and answers once the install has ended, with the provider as it is after it.
func (c *Client) ChatInstall(ctx context.Context, agent, provider string, cancel bool) (protocol.ChatInstallResult, error) {
	l, err := c.accounts(agent)
	if err != nil {
		return protocol.ChatInstallResult{}, err
	}
	var started installState
	if cancel {
		var answer struct {
			Accepted bool `json:"accepted"`
		}
		err = l.Call(ctx, "install/cancel", map[string]any{"provider": provider}, &answer)
		if err == nil && !answer.Accepted {
			err = fmt.Errorf("no install of %s is running", provider)
		}
	} else {
		err = l.Call(ctx, "install/start", map[string]any{"provider": provider}, &started)
	}
	if err != nil {
		return protocol.ChatInstallResult{}, err
	}
	var end *installState
	err = watchUntil(ctx, l, "install/watch", func(states []installState, first bool) bool {
		state := latest(states, provider)
		if state == nil || (started.Install != "" && state.Install != started.Install) {
			return first
		}
		end = state
		return state.ended()
	})
	switch {
	case err != nil:
		return protocol.ChatInstallResult{}, err
	case end == nil || !end.ended():
		return protocol.ChatInstallResult{}, fmt.Errorf("the %s server has no record of %s's install", l.b.name, provider)
	}
	providers, err := c.ChatProviders(ctx, agent, true)
	if err != nil {
		return protocol.ChatInstallResult{}, err
	}
	for _, p := range providers {
		if p.ID == provider {
			return protocol.ChatInstallResult{Install: end.install(), Provider: p}, nil
		}
	}
	return protocol.ChatInstallResult{}, fmt.Errorf("the %s server no longer lists %s", l.b.name, provider)
}

// ChatRemove removes the program of provider that agent's server installed.
func (c *Client) ChatRemove(ctx context.Context, agent, provider string) error {
	l, err := c.accounts(agent)
	if err != nil {
		return err
	}
	return l.Call(ctx, "install/remove", map[string]any{"provider": provider}, nil)
}

func (s installState) install() protocol.ChatInstall {
	return protocol.ChatInstall{Provider: s.Provider, Phase: s.Phase, Message: optional(s.Message)}
}
