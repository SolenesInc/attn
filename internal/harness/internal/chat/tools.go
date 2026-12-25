package chat

import (
	"cmp"
	"maps"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/harness"
)

type Tools struct {
	Attn      *harness.AgentTools
	LaunchMap string
	Plugins   []MCPServer
}

type MCPServer struct {
	Name            string
	URL             string
	Headers         map[string]string
	ExpandedHeaders map[string]string
	Command         string
	Args            []string
	Env             map[string]string
	ExpandedEnv     map[string]string
}

func (t Tools) HasAttn() bool { return t.Attn != nil }

func (c *Chat) Tools(shows string) Tools {
	var out Tools
	if c.h.def.HTTPTools {
		if tools, offered := c.h.host.ChatTools(c.id, shows); offered {
			if c.h.def.MapAtLaunch {
				tools, out.LaunchMap = tools.MapAtLaunch()
			}
			out.Attn = &tools
		}
	}
	plugins := c.h.host.PluginMCPServers()
	if len(plugins) == 0 {
		return out
	}
	lookup := harness.UserEnvLookup(c.h.host)
	sorted := slices.Clone(plugins)
	slices.SortFunc(sorted, func(a, b harness.MCPServer) int { return cmp.Compare(a.Name, b.Name) })
	for _, srv := range sorted {
		if srv.Name == "" || strings.EqualFold(srv.Name, "attn") {
			continue
		}
		switch {
		case srv.URL != "" && c.h.def.HTTPTools:
			out.Plugins = append(out.Plugins, MCPServer{
				Name:            srv.Name,
				URL:             srv.URL,
				Headers:         maps.Clone(srv.Headers),
				ExpandedHeaders: harness.ExpandEnvMap(srv.Headers, lookup),
			})
		case srv.URL == "" && srv.Command != "":
			out.Plugins = append(out.Plugins, MCPServer{
				Name:        srv.Name,
				Command:     srv.Command,
				Args:        slices.Clone(srv.Args),
				Env:         maps.Clone(srv.Env),
				ExpandedEnv: harness.ExpandEnvMap(srv.Env, lookup),
			})
		}
	}
	return out
}
