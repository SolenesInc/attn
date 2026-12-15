// Package builtin holds the harnesses built into attn.
package builtin

import (
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/acp"
	"github.com/victorarias/attn/internal/harness/internal/acpdef"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/harness/internal/codex"
	"github.com/victorarias/attn/internal/harness/internal/opencode"
	"github.com/victorarias/attn/internal/harness/internal/plugin"
	"github.com/victorarias/attn/internal/harnesshost"
)

// Chats are what the chat harnesses share: the harness hosts their agents run in and the chat log, each made on
// first use.
type Chats struct {
	Hosts func() (*harnesshost.Hosts, error)
	Log   func() (*chatlog.Log, error)
}

// All are the built-in harnesses with their adapters, their chats kept by chats.
func All(host func(owner string) harness.Host, chats Chats) []harness.Harness {
	terminals := map[harness.ID]harness.Adapter{claude.Harness().ID: claude.New(host("")), codex.Harness().ID: codex.New(host), acpdef.OpenCode.ID(): opencode.New(host)}
	all := make([]harness.Harness, 0, len(acpdef.Definitions))
	for _, def := range acpdef.Definitions {
		h := def.Harness
		h.Terminal = terminals[h.ID]
		h.Chat = acp.New(def, h.Terminal, host(""), acp.Deps{Hosts: chats.Hosts, Log: chats.Log})
		all = append(all, h)
	}
	return all
}

// PluginHarnesses are the harnesses of the agents plugins register.
type PluginHarnesses interface {
	Harnesses() []harness.Harness
	// Unconnected is the harness of an agent no connected plugin registers.
	Unconnected(id harness.ID) harness.Harness
}

// Plugins are the harnesses of the agents plugins register through plugins.
func Plugins(host harness.Host, plugins harness.PluginHost) PluginHarnesses {
	return plugin.New(host, plugins)
}
