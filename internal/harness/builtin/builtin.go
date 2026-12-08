// Package builtin holds the harnesses built into attn.
package builtin

import (
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/appserver"
	"github.com/victorarias/attn/internal/harness/internal/acp"
	"github.com/victorarias/attn/internal/harness/internal/acpdef"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/harness/internal/codex"
	"github.com/victorarias/attn/internal/harness/internal/plugin"
	"github.com/victorarias/attn/internal/harness/internal/sigma"
	"github.com/victorarias/attn/internal/harnesshost"
)

// Chats are what the chat harnesses share: the harness hosts their agents run in and the chat log, each made on
// first use.
type Chats struct {
	Hosts func() (*harnesshost.Hosts, error)
	Log   func() (*chatlog.Log, error)
}

// All are the built-in harnesses, their servers bound on servers and their chats kept by chats.
func All(host func(owner string) harness.Host, servers *appserver.Client, chats Chats) []harness.Harness {
	all := []harness.Harness{claude.New(host("")), codex.New(host), sigma.New(host(""), servers)}
	for _, def := range acpdef.Definitions {
		all = append(all, acp.New(def, host(""), acp.Deps{Hosts: chats.Hosts, Log: chats.Log}))
	}
	return all
}

// PluginHarnesses are the harnesses of the agents plugins register.
type PluginHarnesses interface {
	Harnesses() []harness.Harness
	// Unconnected is the harness of an agent no connected plugin registers.
	Unconnected(id harness.ID) harness.Harness
}

// Plugins are the harnesses of the agents plugins register through plugins, their servers bound on servers.
func Plugins(host harness.Host, servers *appserver.Client, plugins harness.PluginHost) PluginHarnesses {
	return plugin.New(host, servers, plugins)
}
