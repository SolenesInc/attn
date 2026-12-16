package launchenv

import (
	"slices"
	"strings"
)

type Agent struct {
	Name    string
	Caller  string
	Attn    string
	Own     []string
	Routing []string
}

func (a Agent) Env(env []string) []string {
	env = WithActiveAttnFirst(env, a.Attn)
	env = Without(env, "ATTN_TERMINAL_ID", "ATTN_SESSION_ID", "ATTN_AGENT")
	if a.Name != "" {
		inside := []string{"ATTN_INSIDE_APP=1", "ATTN_TERMINAL_ID=" + a.Caller, "ATTN_AGENT=" + a.Name}
		if a.Attn != "" {
			inside = append(inside, "ATTN_WRAPPER_PATH="+a.Attn)
		}
		env = MergeEnvironment(env, inside)
	}
	return MergeEnvironment(MergeEnvironment(env, a.Own), a.Routing)
}

func Without(env []string, keys ...string) []string {
	out := make([]string, 0, len(env))
	for _, entry := range env {
		key, _, _ := strings.Cut(entry, "=")
		if !slices.Contains(keys, key) {
			out = append(out, entry)
		}
	}
	return out
}
