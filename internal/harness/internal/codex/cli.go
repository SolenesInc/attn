package codex

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"path/filepath"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/toolhome"
)

const (
	codexDisplayName       = "Codex"
	codexDefaultExecutable = "codex"
	codexExecutableEnvVar  = "ATTN_CODEX_EXECUTABLE"
)

type codexCLI struct{}

var _ headless.TaskProvider = codexCLI{}

func resolveExecutable(configured string) string {
	return harness.ResolveExecutable(codexExecutableEnvVar, configured, codexDefaultExecutable)
}

func addDirArgs(dirs []string) []string {
	args := make([]string, 0, len(dirs)*2)
	for _, dir := range dirs {
		if dir = strings.TrimSpace(dir); dir != "" {
			args = append(args, "--add-dir", dir)
		}
	}
	return args
}

func buildArgs(executable string, req harness.LaunchRequest, remote string, overrides []string) []string {
	args := []string{executable}
	if req.Conversation != "" {
		args = append(args, "resume", req.Conversation)
	} else if req.Picker {
		args = append(args, "resume")
	}
	if remote != "" {
		args = append(args, "--remote", remote, "-c", "check_for_update_on_startup=false")
	}

	for _, override := range overrides {
		if strings.TrimSpace(override) == "" {
			continue
		}
		args = append(args, "-c", override)
	}

	args = append(args, "-C", req.Dir)
	if remote == "" {
		args = append(args, addDirArgs(req.AwarenessDirs)...)
		args = append(args, codexPermissionArgs(req.Options)...)
	}
	if model := strings.TrimSpace(req.Options.Model); model != "" {
		args = append(args, "--model", model)
	}
	args = append(args, codexContextWindowCapArgs(req.Options.ContextCap)...)
	if effort := strings.TrimSpace(req.Options.Effort); effort != "" {
		args = append(args, "-c", `model_reasoning_effort="`+effort+`"`)
	}
	if strings.TrimSpace(req.InitialPrompt) != "" {
		args = append(args, "--", req.InitialPrompt)
	}

	return args
}

func codexPermissionArgs(opts harness.LaunchOptions) []string {
	if opts.Yolo {
		return []string{"--dangerously-bypass-approvals-and-sandbox"}
	}
	if opts.AutoApprove {
		return []string{"-c", `approval_policy="on-request"`, "-c", `approvals_reviewer="auto_review"`}
	}
	return nil
}

func buildEnv(req harness.LaunchRequest, socketPath, wrapperPath string, tools *harness.AgentTools, extraEnv []string) []string {
	env := make([]string, 0, len(extraEnv)+5)
	env = append(env, extraEnv...)
	env = append(env,
		"ATTN_TERMINAL_ID="+string(req.Terminal),
		"ATTN_AGENT="+codexID,
	)
	if wrapper := strings.TrimSpace(wrapperPath); wrapper != "" {
		env = append(env, "ATTN_WRAPPER_PATH="+wrapper)
	}
	if socketPath != "" {
		env = append(env, "ATTN_SOCKET_PATH="+socketPath)
	}
	if tools != nil {
		env = append(env, harness.AgentCredentialEnv+"="+tools.Credential)
	}
	return env
}

func BuildArgsForPromptTest(req harness.LaunchRequest, socketPath, wrapperPath string) []string {
	overrides, _ := generateConfigOverrides(req, socketPath, wrapperPath, "", nil, nil, nil)
	return buildArgs(codexDefaultExecutable, req, "", overrides)
}

func HeadlessArgs(request headless.TaskRequest, window int, instructionsPath string) []string {
	return codexToolFreeHeadlessArgs(request, window, instructionsPath)
}

func (codexCLI) RunHeadlessTask(ctx context.Context, request headless.TaskRequest) (headless.TaskResult, error) {
	window := headless.ContextWindowCap()
	schemaPath, removeSchema, err := writeCodexOutputSchema(request)
	if err != nil {
		return headless.TaskResult{}, err
	}
	defer removeSchema()
	instructionsPath, removeInstructions, err := headless.WriteSystemPrompt(request)
	if err != nil {
		return headless.TaskResult{}, err
	}
	defer removeInstructions()
	args := codexHeadlessArgs(request, window, instructionsPath)
	if request.DisableTools {
		args = codexToolFreeHeadlessArgs(request, window, instructionsPath)
	}
	if schemaPath != "" {
		args = append(args, "--output-schema", schemaPath)
	}
	args = append(args, codexPromptFromStdin)
	result, stdout, err := headless.RunCommand(ctx, request.Executable, args, request.Prompt, request.WorkDir, "codex", codexHeadlessEnv, request.UserEnv, codexReportedFailure)
	if err != nil {
		return result, err
	}
	result.Text = parseCodexFinalText(stdout)
	usage := parseCodexTurnUsage(stdout)
	result.InputTokens, result.OutputTokens = usage.InputTokens, usage.OutputTokens
	result.CacheReadTokens, result.CacheWriteTokens = usage.CachedInputTokens, usage.CacheWriteInputTokens
	return result, nil
}

type codexTurnUsage struct {
	InputTokens           int `json:"input_tokens"`
	CachedInputTokens     int `json:"cached_input_tokens"`
	CacheWriteInputTokens int `json:"cache_write_input_tokens"`
	OutputTokens          int `json:"output_tokens"`
}

func parseCodexTurnUsage(stdout []byte) codexTurnUsage {
	var last codexTurnUsage
	for _, raw := range bytes.Split(stdout, []byte("\n")) {
		var event struct {
			Type  string         `json:"type"`
			Usage codexTurnUsage `json:"usage"`
		}
		if json.Unmarshal(bytes.TrimSpace(raw), &event) != nil || event.Type != "turn.completed" {
			continue
		}
		last = event.Usage
	}
	return last
}

func writeCodexOutputSchema(request headless.TaskRequest) (string, func(), error) {
	if len(request.OutputSchema) == 0 {
		return "", func() {}, nil
	}
	path, remove, err := headless.WriteFile("codex-output-schema-*.json", request.OutputSchema)
	if err != nil {
		return "", func() {}, fmt.Errorf("write Codex output schema: %w", err)
	}
	return path, remove, nil
}

const codexPromptFromStdin = "-"

var codexFeatureLockSettings = []CodexSetting{
	{Key: "features.apps", Value: false},
	{Key: "features.hooks", Value: false},
	{Key: "features.plugins", Value: false},
	{Key: "features.browser_use", Value: false},
	{Key: "features.in_app_browser", Value: false},
	{Key: "features.computer_use", Value: false},
	{Key: "features.image_generation", Value: false},
	{Key: "features.memories", Value: false},
	{Key: "features.multi_agent", Value: false},
	{Key: "features.goals", Value: false},
	{Key: "features.shell_snapshot", Value: false},
	{Key: "features.standalone_web_search", Value: false},
	{Key: "features.tool_suggest", Value: false},
	{Key: "features.workspace_dependencies", Value: false},
}

var codexNoToolSettings = []CodexSetting{
	{Key: "approval_policy", Value: "never"},
	{Key: "features.shell_tool", Value: false},
	{Key: "features.unified_exec", Value: false},
	{Key: "web_search", Value: "disabled"},
	{Key: "features.view_image", Value: false},
	{Key: "features.sleep_tool", Value: false},
	{Key: "tools.experimental_request_user_input.enabled", Value: false},
	{Key: "agents.enabled", Value: false},
	{Key: "skills.include_instructions", Value: false},
	{Key: "include_permissions_instructions", Value: false},
	{Key: "include_apps_instructions", Value: false},
	{Key: "include_collaboration_mode_instructions", Value: false},
	{Key: "include_environment_context", Value: false},
}

func codexSettingArgs(settings []CodexSetting) []string {
	args := make([]string, 0, 2*len(settings))
	for _, setting := range settings {
		args = append(args, "-c", setting.Override())
	}
	return args
}

func codexFeatureLocks() []string {
	return codexSettingArgs(codexFeatureLockSettings)
}

func CodexToolFreeConfig(userMCPServers []string) map[string]any {
	config := map[string]any{}
	for _, setting := range slices.Concat(codexNoToolSettings, codexFeatureLockSettings) {
		config[setting.Key] = setting.Value
	}
	if window := headless.ContextWindowCap(); window > 0 {
		config["model_auto_compact_token_limit"] = window
	}
	for _, name := range userMCPServers {
		config["mcp_servers."+name+".enabled"] = false
	}
	return config
}

func codexContextWindowCapArgs(window int) []string {
	if window <= 0 {
		return nil
	}
	return []string{"-c", "model_auto_compact_token_limit=" + strconv.Itoa(window)}
}

func parseCodexFinalText(stdout []byte) string {
	last := ""
	for _, raw := range bytes.Split(stdout, []byte("\n")) {
		line := bytes.TrimSpace(raw)
		if len(line) == 0 {
			continue
		}
		var event struct {
			Type string `json:"type"`
			Item struct {
				Type string `json:"type"`
				Text string `json:"text"`
			} `json:"item"`
		}
		if err := json.Unmarshal(line, &event); err != nil {
			continue
		}
		if event.Type == "item.completed" && event.Item.Type == "agent_message" {
			if text := strings.TrimSpace(event.Item.Text); text != "" {
				last = text
			}
		}
	}
	return last
}

func codexReportedFailure(stdout []byte) string {
	var messages []string
	for _, raw := range bytes.Split(stdout, []byte("\n")) {
		var event struct {
			Type    string `json:"type"`
			Message string `json:"message"`
			Error   struct {
				Message string `json:"message"`
			} `json:"error"`
		}
		if json.Unmarshal(bytes.TrimSpace(raw), &event) != nil {
			continue
		}
		switch event.Type {
		case "error":
			messages = append(messages, event.Message)
		case "turn.failed":
			messages = append(messages, event.Error.Message)
		}
	}
	return strings.Join(messages, "\n")
}

func codexHeadlessArgs(request headless.TaskRequest, window int, instructionsPath string) []string {
	args := []string{
		"exec",
		"--json",
		"--ephemeral",
		"--ignore-user-config",
		"--ignore-rules",
		"--strict-config",
		"--skip-git-repo-check",
		"--sandbox", "workspace-write",
		"-m", strings.TrimSpace(request.Model),
		"-c", `approval_policy="never"`,
	}
	if effort := strings.TrimSpace(request.ReasoningEffort); effort != "" {
		args = append(args, "-c", `model_reasoning_effort="`+effort+`"`)
	}
	for _, root := range request.ExtraWritableRoots {
		root = strings.TrimSpace(root)
		if root == "" {
			continue
		}
		args = append(args, "--add-dir", root)
	}
	args = append(args, codexFeatureLocks()...)
	args = append(args, codexContextWindowCapArgs(window)...)
	return append(args, codexInstructionsArgs(instructionsPath)...)
}

func codexInstructionsArgs(instructionsPath string) []string {
	if instructionsPath == "" {
		return nil
	}
	return []string{"-c", "model_instructions_file=" + tomlString(instructionsPath)}
}

func tomlString(value string) string {
	quoted, _ := json.Marshal(value)
	return string(quoted)
}

func codexToolFreeHeadlessArgs(request headless.TaskRequest, window int, instructionsPath string) []string {
	args := []string{
		"exec",
		"--json",
		"--ephemeral",
		"--ignore-user-config",
		"--ignore-rules",
		"--strict-config",
		"--skip-git-repo-check",
		"--sandbox", "read-only",
		"-m", strings.TrimSpace(request.Model),
	}
	args = append(args, codexSettingArgs(codexNoToolSettings)...)
	if effort := strings.TrimSpace(request.ReasoningEffort); effort != "" {
		args = append(args, "-c", `model_reasoning_effort="`+effort+`"`)
	}
	args = append(args, codexFeatureLocks()...)
	args = append(args, codexContextWindowCapArgs(window)...)
	return append(args, codexInstructionsArgs(instructionsPath)...)
}

func generateConfigOverrides(req harness.LaunchRequest, socketPath, wrapperPath, remote string, tools *harness.AgentTools, pluginMCP []harness.MCPServer, lookup func(string) string) ([]string, []string) {
	var overrides, extraEnv []string
	if req.Guidance.Crew != "" && remote == "" {
		overrides = append(overrides, "features.memories=false", "memories.generate_memories=false")
	}
	if remote == "" {
		overrides = append(overrides, GenerateCodexConfigOverrides(string(req.Terminal), socketPath, wrapperPath, req.Guidance)...)
		if len(pluginMCP) > 0 {
			var settings []CodexSetting
			settings, extraEnv = CodexPluginMCPServers(pluginMCP, lookup, false)
			for _, setting := range settings {
				overrides = append(overrides, setting.Override())
			}
		}
		if tools != nil {
			for _, setting := range CodexAgentToolServer(tools.URL, CodexSetting{Key: "bearer_token_env_var", Value: harness.AgentCredentialEnv}) {
				overrides = append(overrides, setting.Override())
			}
		}
	}
	return overrides, extraEnv
}

var codexHeadlessEnv = headless.Env{
	Names:    []string{"CODEX_HOME", "CODEX_ACCESS_TOKEN", "CODEX_API_KEY", "CODEX_CA_CERTIFICATE"},
	Prefixes: []string{"OPENAI_", "AZURE_OPENAI_", "AWS_", "GOOGLE_"},
	Extra: func(filtered []string) []string {
		if strings.TrimSpace(launchenv.Lookup(filtered, "CODEX_HOME")) != "" {
			return nil
		}
		if homeDir, err := toolhome.Dir(); err == nil && strings.TrimSpace(homeDir) != "" {
			return []string{"CODEX_HOME=" + filepath.Join(homeDir, ".codex")}
		}
		return nil
	},
}
