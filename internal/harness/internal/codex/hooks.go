package codex

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/prompts"
)

func GenerateCodexConfigOverrides(terminalID, socketPath, wrapperPath string, launch prompts.Launch) []string {
	wrapper := hookWrapper(wrapperPath)
	overrides := []string{
		"shell_environment_policy.set.ATTN_TERMINAL_ID=" + strconv.Quote(strings.TrimSpace(terminalID)),
		"shell_environment_policy.set.ATTN_WRAPPER_PATH=" + strconv.Quote(wrapper),
	}
	overrides = append(overrides, codexHookOverrides(codexHookCommand(wrapper, ""))...)
	if socket := strings.TrimSpace(socketPath); socket != "" {
		overrides = append(overrides,
			"shell_environment_policy.set.ATTN_SOCKET_PATH="+strconv.Quote(socket),
		)
	}
	if instructions := launch.Instructions(); instructions != "" {
		overrides = append(overrides, "developer_instructions="+strconv.Quote(instructions))
	}
	return overrides
}

type CodexSetting struct {
	Key   string
	Value any
}

func (s CodexSetting) Override() string {
	value, _ := json.Marshal(s.Value)
	return s.Key + "=" + string(value)
}

func CodexAgentToolServer(url string, auth CodexSetting) []CodexSetting {
	const key = "mcp_servers.attn."
	settings := []CodexSetting{
		{key + "url", url},
		{key + auth.Key, auth.Value},
	}
	for _, tool := range harness.ApprovedAgentTools {
		settings = append(settings, CodexSetting{key + "tools." + tool + ".approval_mode", "approve"})
	}
	return settings
}

func CodexPluginMCPServers(servers []harness.MCPServer, lookup func(string) string, allowDirectSecrets bool) ([]CodexSetting, []string) {
	var settings []CodexSetting
	var extraEnv []string
	envIndex := 0
	for _, srv := range servers {
		if srv.Name == "" || strings.EqualFold(srv.Name, "attn") {
			continue
		}
		prefix := "mcp_servers." + srv.Name + "."
		if srv.URL != "" {
			settings = append(settings, CodexSetting{Key: prefix + "url", Value: srv.URL})
			for _, header := range slices.Sorted(maps.Keys(srv.Headers)) {
				raw := srv.Headers[header]
				if envVar, ok := harness.BearerEnvRef(header, raw); ok {
					settings = append(settings, CodexSetting{Key: prefix + "bearer_token_env_var", Value: envVar})
					continue
				}
				segment := codexKeySegment(header)
				if envVar, ok := harness.SingleEnvRef(raw); ok {
					settings = append(settings, CodexSetting{Key: prefix + "env_http_headers." + segment, Value: envVar})
					continue
				}
				if harness.HasEnvRef(raw) {
					expanded := harness.ExpandEnvTemplate(raw, lookup)
					if allowDirectSecrets {
						settings = append(settings, CodexSetting{Key: prefix + "http_headers." + segment, Value: expanded})
					} else {
						envIndex++
						varName := fmt.Sprintf("ATTN_PLUGIN_MCP_HDR_%d", envIndex)
						extraEnv = append(extraEnv, varName+"="+expanded)
						settings = append(settings, CodexSetting{Key: prefix + "env_http_headers." + segment, Value: varName})
					}
					continue
				}
				settings = append(settings, CodexSetting{Key: prefix + "http_headers." + segment, Value: raw})
			}
			continue
		}
		if srv.Command != "" {
			settings = append(settings, CodexSetting{Key: prefix + "command", Value: srv.Command})
			if len(srv.Args) > 0 {
				settings = append(settings, CodexSetting{Key: prefix + "args", Value: srv.Args})
			}
			var envVars []string
			for _, key := range slices.Sorted(maps.Keys(srv.Env)) {
				raw := srv.Env[key]
				if envVar, ok := harness.SingleEnvRef(raw); ok && envVar == key {
					envVars = append(envVars, key)
					continue
				}
				if harness.HasEnvRef(raw) {
					expanded := harness.ExpandEnvTemplate(raw, lookup)
					if allowDirectSecrets {
						settings = append(settings, CodexSetting{Key: prefix + "env." + key, Value: expanded})
					} else {
						extraEnv = append(extraEnv, key+"="+expanded)
						envVars = append(envVars, key)
					}
					continue
				}
				settings = append(settings, CodexSetting{Key: prefix + "env." + key, Value: raw})
			}
			if len(envVars) > 0 {
				settings = append(settings, CodexSetting{Key: prefix + "env_vars", Value: envVars})
			}
		}
	}
	return settings, extraEnv
}

func codexKeySegment(segment string) string {
	for i := 0; i < len(segment); i++ {
		c := segment[i]
		if !((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-') {
			return strconv.Quote(segment)
		}
	}
	return segment
}

func GenerateCodexServerConfigOverrides(wrapperPath, socketPath, profile string) []string {
	wrapper := hookWrapper(wrapperPath)
	environment := "env " + shellQuote(SharedProfileEnv+"="+profile) + " " + shellQuote("ATTN_TERMINAL_ID=") + " " + shellQuote("ATTN_SESSION_ID=") + " "
	overrides := codexHookOverrides(codexHookCommand(wrapper, environment))
	for _, env := range [][2]string{
		{SharedProfileEnv, profile},
		{"ATTN_TERMINAL_ID", ""},
		{"ATTN_SESSION_ID", ""},
		{"ATTN_AGENT", "codex"},
		{"ATTN_SOCKET_PATH", strings.TrimSpace(socketPath)},
		{"ATTN_WRAPPER_PATH", wrapper},
	} {
		overrides = append(overrides, "shell_environment_policy.set."+env[0]+"="+strconv.Quote(env[1]))
	}
	return overrides
}

func hookWrapper(wrapperPath string) string {
	if wrapper := strings.TrimSpace(wrapperPath); wrapper != "" {
		return wrapper
	}
	return "attn"
}

func codexHookCommand(wrapper, prefix string) func(args ...string) string {
	return func(args ...string) string {
		parts := []string{shellQuote(wrapper)}
		for _, arg := range args {
			parts = append(parts, shellQuote(arg))
		}
		return prefix + strings.Join(parts, " ")
	}
}

func codexHookOverrides(command func(args ...string) string) []string {
	hook := func(command string) string {
		return fmt.Sprintf(`{ type = "command", command = %s, timeout = 5 }`, strconv.Quote(command))
	}
	group := func(matcher string, command string) string {
		if strings.TrimSpace(matcher) == "" {
			return fmt.Sprintf(`[{ hooks = [%s] }]`, hook(command))
		}
		return fmt.Sprintf(`[{ matcher = %s, hooks = [%s] }]`, strconv.Quote(matcher), hook(command))
	}

	sessionStart := command("_hook-session-start")
	userPromptSubmit := command("_hook-state", "working", "user_prompt_submit")
	permissionRequest := command("_hook-state", "pending_approval")
	preToolUse := command("_hook-state", "working")
	postToolUse := command("_hook-tool-use")
	stop := command("_hook-stop")

	return []string{
		"features.hooks=true",
		"features.terminal_resize_reflow=true",
		trustedHashOverrides([]codexHookTrustEntry{
			{eventKey: "session_start", matcher: "startup|resume|clear|compact", command: sessionStart},
			{eventKey: "user_prompt_submit", command: userPromptSubmit},
			{eventKey: "permission_request", matcher: "*", command: permissionRequest},
			{eventKey: "pre_tool_use", matcher: "*", command: preToolUse},
			{eventKey: "post_tool_use", matcher: "*", command: postToolUse},
			{eventKey: "stop", command: stop},
		}),
		"hooks.SessionStart=" + group("startup|resume|clear|compact", sessionStart),
		"hooks.UserPromptSubmit=" + group("", userPromptSubmit),
		"hooks.PermissionRequest=" + group("*", permissionRequest),
		"hooks.PreToolUse=" + group("*", preToolUse),
		"hooks.PostToolUse=" + group("*", postToolUse),
		"hooks.Stop=" + group("", stop),
	}
}

type codexHookTrustEntry struct {
	eventKey string
	matcher  string
	command  string
}

func trustedHashOverrides(entries []codexHookTrustEntry) string {
	parts := make([]string, 0, len(entries))
	for _, entry := range entries {
		key := fmt.Sprintf("/<session-flags>/config.toml:%s:0:0", entry.eventKey)
		parts = append(parts, fmt.Sprintf(
			"%s = { trusted_hash = %s }",
			strconv.Quote(key),
			strconv.Quote(commandHookHash(entry.eventKey, entry.matcher, entry.command)),
		))
	}
	return fmt.Sprintf("hooks.state={ %s }", strings.Join(parts, ", "))
}

func commandHookHash(eventKey, matcher, command string) string {
	group := map[string]any{
		"event_name": eventKey,
		"hooks": []any{
			map[string]any{
				"async":   false,
				"command": command,
				"timeout": 5,
				"type":    "command",
			},
		},
	}
	if normalized := normalizedMatcher(eventKey, matcher); normalized != "" {
		group["matcher"] = normalized
	}

	serialized, err := json.Marshal(group)
	if err != nil {
		panic(fmt.Sprintf("failed to hash Codex hook identity: %v", err))
	}
	sum := sha256.Sum256(serialized)
	return "sha256:" + hex.EncodeToString(sum[:])
}

func normalizedMatcher(eventKey, matcher string) string {
	switch eventKey {
	case "user_prompt_submit", "stop":
		return ""
	default:
		return strings.TrimSpace(matcher)
	}
}

func shellQuote(value string) string {
	if value == "" {
		return "''"
	}
	return "'" + strings.ReplaceAll(value, "'", "'\\''") + "'"
}
