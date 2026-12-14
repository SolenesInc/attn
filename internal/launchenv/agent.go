package launchenv

import (
	"slices"
	"strings"
)

// Agent is attn's part of an agent process's environment, the same for an agent in a terminal and one in a chat.
type Agent struct {
	// Name is the harness the process runs; a shell has none, and gets no caller.
	Name string
	// Caller is the id the daemon resolves to the process's session.
	Caller string
	// Attn is the attn executable the process finds first on PATH.
	Attn string
	// Own is the process's own variables, over attn's caller variables.
	Own []string
	// Routing is the daemon's instance routing, over everything, so the process reaches the daemon that started it.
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

// Without is env with no entry named by keys.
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
