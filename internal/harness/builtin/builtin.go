package builtin

import (
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/acp"
	"github.com/victorarias/attn/internal/harness/internal/attnx"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/harness/internal/codex"
	"github.com/victorarias/attn/internal/harness/internal/opencode"
	"github.com/victorarias/attn/internal/harness/internal/plugin"
	"github.com/victorarias/attn/internal/harness/internal/streamjson"
	"github.com/victorarias/attn/internal/harnesshost"
)

type Chats struct {
	Hosts func() (*harnesshost.Hosts, error)
	Log   func() (*chatlog.Log, error)
}

func All(host func(owner string) harness.Host, chats Chats) []harness.Harness {
	terminals := map[harness.ID]harness.Adapter{claude.Harness().ID: claude.New(host("")), codex.Harness().ID: codex.New(host), chatdef.OpenCode.ID(): opencode.New(host)}
	all := make([]harness.Harness, 0, len(chatdef.Definitions))
	for _, def := range chatdef.Definitions {
		h := def.Harness
		h.Terminal = terminals[h.ID]
		h.Chat = chatAdapters[def.Protocol](def, h.Terminal, host(""), chat.Deps{Hosts: chats.Hosts, Log: chats.Log})
		all = append(all, h)
	}
	return all
}

var chatAdapters = map[chatdef.Protocol]func(chatdef.Definition, harness.Adapter, harness.Host, chat.Deps) harness.ChatAdapter{
	chatdef.ACP:        acp.New,
	chatdef.StreamJSON: streamjson.New,
	chatdef.AttnxServe: attnx.New,
}

type PluginHarnesses interface {
	Harnesses() []harness.Harness
	Unconnected(id harness.ID) harness.Harness
}

func Plugins(host harness.Host, plugins harness.PluginHost) PluginHarnesses {
	return plugin.New(host, plugins)
}

func ClaudeIdentity(env []string) []string { return claude.Identity(env) }
