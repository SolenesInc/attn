package claude

import (
	"slices"
	"strings"
)

const claudeEntrypoint = "attn"

var claudeParentSessionVariables = []string{
	"CLAUDECODE",
	"CLAUDE_CODE_SESSION_ID",
	"CLAUDE_CODE_HOST_SESSION_ID",
	"CLAUDE_CODE_CHILD_SESSION",
	"CLAUDE_CODE_SESSION_ATTENDED",
	"CLAUDE_CODE_MESSAGING_SOCKET",
	"CLAUDE_CODE_MESSAGING_TOKEN",
	"CLAUDE_CODE_EXECPATH",
	"CLAUDE_CODE_DESKTOP_APP_VERSION",
	"CLAUDE_EFFORT",
	"CLAUDE_PID",
	"CLAUDE_AGENT_SDK_VERSION",
	"CLAUDE_CODE_ENTRYPOINT",
}

func Identity(env []string) []string {
	named := slices.DeleteFunc(slices.Clone(env), func(kv string) bool {
		name, _, _ := strings.Cut(kv, "=")
		return slices.Contains(claudeParentSessionVariables, name)
	})
	named = append(named, "CLAUDE_CODE_ENTRYPOINT="+claudeEntrypoint)
	if !slices.ContainsFunc(named, func(kv string) bool { return strings.HasPrefix(kv, "CLAUDE_CODE_ARTIFACT=") }) {
		named = append(named, "CLAUDE_CODE_ARTIFACT=0")
	}
	return named
}
