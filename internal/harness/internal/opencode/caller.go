package opencode

import (
	"strings"

	"github.com/victorarias/attn/internal/harness"
)

const (
	ProfileEnv       = "ATTN_OPENCODE_PROFILE"
	ConversationEnv  = "OPENCODE_SESSION_ID"
	serverToolPrefix = "opencode:"
	toolCallLimit    = 600_000
)

func toolSubject(profile string) string { return serverToolPrefix + profile }

func (r *runtime) mcpServers(profile string) map[string]any {
	servers := map[string]any{}
	for _, s := range r.host.PluginMCPServers() {
		if s.Name == "" || strings.EqualFold(s.Name, "attn") {
			continue
		}
		switch {
		case s.URL != "":
			servers[s.Name] = map[string]any{"type": "remote", "url": s.URL, "headers": envRefs(s.Headers)}
		case s.Command != "":
			servers[s.Name] = map[string]any{"type": "local", "command": append([]string{s.Command}, s.Args...), "environment": envRefs(s.Env)}
		}
	}
	if tools, ok := r.host.ServerTools(toolSubject(profile)); ok {
		servers["attn"] = map[string]any{"type": "remote", "url": tools.URL, "headers": map[string]string{"Authorization": "Bearer " + tools.Credential},
			"oauth": false, "codemode": false, "timeout": map[string]int{"execution": toolCallLimit}}
	}
	return servers
}

func envRefs(values map[string]string) map[string]string {
	out := make(map[string]string, len(values))
	for k, v := range values {
		out[k] = harness.ExpandEnvTemplate(v, func(name string) string { return "{env:" + name + "}" })
	}
	return out
}
