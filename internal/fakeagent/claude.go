package fakeagent

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"

	"github.com/google/uuid"
)

const (
	claudeRestingTitle = "✳ Claude Code"
	claudeBusyTitle    = "✶ Claude Code"
	claudeDefaultModel = "claude-opus-5-5"
)

var claudeComposer = composer{prompt: "❯ ", footer: "  ? for shortcuts", lineFeedInserts: true}

var claudeFlags = flagSpec{
	values: map[string]bool{
		"--session-id": true, "--settings": true, "--append-system-prompt": true,
		"--model": true, "--effort": true, "--advisor": true, "--permission-mode": true, "--plugin-dir": true, "--mcp-config": true,
	},
	variadic: map[string]bool{"--disallowed-tools": true, "--add-dir": true},
	optional: map[string]bool{"-r": true, "--resume": true},
}

type claude struct {
	cfg                 config
	term                *terminal
	hooks               hookSet
	cwd                 string
	conversation        string
	resumed             bool
	transcript          string
	model               string
	permission          string
	prompt              string
	streaming           string
	picker              bool
	terminalReadsStatus bool
	mod                 *fakeMod
	background          []map[string]string
}

var claudePrintFlags = flagSpec{
	values: map[string]bool{
		"--model": true, "--effort": true, "--max-turns": true, "--max-budget-usd": true,
		"--json-schema": true, "--system-prompt-file": true, "--setting-sources": true, "--mcp-config": true,
		"--tools": true, "--allowedTools": true, "--disallowedTools": true,
		"--permission-mode": true, "--output-format": true,
	},
}

const ClaudeVersion = "2.1.310"

func runClaude(cfg config) int {
	if slices.Equal(os.Args[1:], []string{"--version"}) {
		fmt.Println(ClaudeVersion + " (Claude Code)")
		return 0
	}
	if !slices.Contains(os.Args[1:], "--print") && slices.Contains(os.Args[1:], "--input-format") {
		return runClaudeStream(cfg)
	}
	if slices.Contains(os.Args[1:], "--print") && slices.Contains(os.Args[1:], "--input-format") && slices.Contains(os.Args[1:], "--disallowedTools") {
		return claudeSpare(cfg)
	}
	if slices.Contains(os.Args[1:], "--print") && slices.Contains(os.Args[1:], "--input-format") {
		return claudeModelDiscovery(cfg)
	}
	if slices.Contains(os.Args[1:], "--print") || slices.Contains(os.Args[1:], "-p") {
		return claudePrint(claudePrintFlags.parse(os.Args[1:])).serve(cfg)
	}
	return serve(cfg, claudeComposer, &claude{cfg: cfg})
}

func claudePrint(args parsedArgs) headlessRun {
	run := headlessRun{harness: Claude, model: args.value("--model"), effort: args.value("--effort")}
	system, err := readInstructionsFile(args.value("--system-prompt-file"))
	if err != nil {
		run.refusal = "claude --print with an unreadable --system-prompt-file: " + err.Error()
	}
	run.prompt = joinSystemPrompt(system, headlessPrompt(args.positionals))
	if args.has("--mcp-config") {
		run.refusal = "claude --print with MCP tool servers"
	}
	structured := args.has("--json-schema")
	asJSON := args.value("--output-format") == "json"
	run.answer = func(text string) error {
		if !asJSON {
			_, err := fmt.Println(text)
			return err
		}
		result := claudeResult(false, text)
		if structured {
			if !json.Valid([]byte(text)) {
				return fmt.Errorf("claude --json-schema answer is not JSON: %q", text)
			}
			result["structured_output"] = json.RawMessage(text)
		}
		return printJSONLines([]any{claudeInit(run.model), result})
	}
	run.fail = func(message string) {
		if !asJSON {
			fmt.Fprintln(os.Stderr, message)
			return
		}
		_ = printJSONLines([]any{claudeInit(run.model), claudeResult(true, message)})
	}
	return run
}

func claudeInit(model string) map[string]any {
	return map[string]any{"type": "system", "subtype": "init", "tools": []string{}, "mcp_servers": []string{}, "model": model}
}

func claudeResult(failed bool, text string) map[string]any {
	subtype := "success"
	if failed {
		subtype = "error_during_execution"
	}
	result := map[string]any{
		"type":           "result",
		"subtype":        subtype,
		"is_error":       failed,
		"result":         text,
		"num_turns":      1,
		"total_cost_usd": 0,
		"session_id":     uuid.NewString(),
	}
	if !failed {
		result["total_cost_usd"] = FakeCostUSD
		result["usage"] = map[string]int{"input_tokens": FakeTokensIn - FakeCachedTokensIn, "cache_read_input_tokens": FakeCachedTokensIn, "output_tokens": FakeTokensOut}
	}
	return result
}

func (c *claude) begin(term *terminal) error {
	c.term = term
	args := claudeFlags.parse(os.Args[1:])
	var err error
	if c.cwd, err = os.Getwd(); err != nil {
		return err
	}
	c.conversation = args.value("--session-id")
	if args.has("-r", "--resume") {
		c.conversation, c.resumed = args.value("-r", "--resume"), true
		if c.conversation == "" {
			c.conversation, c.resumed, c.picker = uuid.NewString(), false, true
		}
	}
	if c.conversation == "" {
		return errors.New("claude launched without --session-id or -r <id>")
	}
	c.model = args.value("--model")
	if c.model == "" {
		c.model = claudeDefaultModel
	}
	c.permission = claudePermissionMode(args)
	c.prompt = strings.Join(args.afterDashes, " ")
	c.transcript = c.transcriptPath()
	if c.resumed {
		if _, err := os.Stat(c.transcript); err != nil {
			return fmt.Errorf("no conversation found with session ID: %s", c.conversation)
		}
	}
	if c.hooks, err = claudeHooks(args.value("--settings"), c.cwd); err != nil {
		return err
	}
	source := "startup"
	if c.resumed {
		source = "resume"
	}
	c.mod = newFakeMod(args.value("--plugin-dir"))
	c.terminalReadsStatus = term.probeProgramStatus()
	term.title(claudeRestingTitle)
	c.reportStatus("state=idle")
	return c.hooks.run("SessionStart", source, c.hookInput("SessionStart", map[string]any{"source": source}))
}

func (c *claude) transcriptPath() string {
	return filepath.Join(c.cfg.ToolHome, ".claude", "projects", claudeProjectName(c.cwd), c.conversation+".jsonl")
}

func claudePermissionMode(args parsedArgs) string {
	switch {
	case args.has("--dangerously-skip-permissions"):
		return "bypassPermissions"
	case args.value("--permission-mode") != "":
		return args.value("--permission-mode")
	default:
		return "default"
	}
}

var claudeProjectNameUnsafe = regexp.MustCompile(`[^A-Za-z0-9]`)

func claudeProjectName(cwd string) string {
	return claudeProjectNameUnsafe.ReplaceAllString(cwd, "-")
}

func (c *claude) launch() launch {
	return launch{
		Harness:        Claude,
		ConversationID: c.conversation,
		Resumed:        c.resumed,
		ResumePicker:   c.picker,
		PollsAsMod:     c.mod != nil,
	}
}

func (c *claude) initialPrompt() string { return c.prompt }

func (c *claude) hookInput(event string, extra map[string]any) map[string]any {
	input := map[string]any{
		"session_id":      c.conversation,
		"transcript_path": c.transcript,
		"cwd":             c.cwd,
		"permission_mode": c.permission,
		"hook_event_name": event,
	}
	for key, value := range extra {
		input[key] = value
	}
	return input
}

func (c *claude) submit(prompt string) error {
	if strings.TrimSpace(prompt) == "/clear" {
		return c.clear()
	}
	if conversation, ok := strings.CutPrefix(strings.TrimSpace(prompt), "/resume "); ok {
		return c.resume(strings.TrimSpace(conversation))
	}
	if strings.TrimSpace(prompt) == "/branch" {
		return c.branch()
	}
	c.mod.turnStarted()
	c.term.title(claudeBusyTitle)
	c.reportStatus("state=working")
	if err := c.hooks.run("UserPromptSubmit", "", c.hookInput("UserPromptSubmit", map[string]any{"prompt": prompt})); err != nil {
		return err
	}
	return c.record("user", map[string]any{"role": "user", "content": prompt}, map[string]any{"permissionMode": c.permission})
}

func (c *claude) clear() error {
	if err := c.hooks.run("SessionEnd", "clear", c.hookInput("SessionEnd", map[string]any{"reason": "clear"})); err != nil {
		return err
	}
	c.conversation, c.resumed = uuid.NewString(), false
	c.transcript = c.transcriptPath()
	if err := c.record("system", nil, map[string]any{"subtype": "local_command", "content": "Conversation cleared"}); err != nil {
		return err
	}
	return c.hooks.run("SessionStart", "clear", c.hookInput("SessionStart", map[string]any{"source": "clear"}))
}

// branch moves to a new conversation holding a copy of this one's transcript, as real Claude's /branch does:
// SessionEnd resume, then SessionStart fork.
func (c *claude) branch() error {
	history, err := os.ReadFile(c.transcript)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if err := c.hooks.run("SessionEnd", "resume", c.hookInput("SessionEnd", map[string]any{"reason": "resume"})); err != nil {
		return err
	}
	c.conversation, c.resumed = uuid.NewString(), false
	c.transcript = c.transcriptPath()
	if err := os.WriteFile(c.transcript, history, 0o644); err != nil {
		return err
	}
	return c.hooks.run("SessionStart", "fork", c.hookInput("SessionStart", map[string]any{"source": "fork"}))
}

// resume moves to another conversation as real Claude's /resume does: SessionEnd, then SessionStart
// carrying the conversation it resumed.
func (c *claude) resume(conversation string) error {
	transcript := filepath.Join(filepath.Dir(c.transcript), conversation+".jsonl")
	if _, err := os.Stat(transcript); err != nil {
		return fmt.Errorf("no conversation found with session ID: %s", conversation)
	}
	if err := c.hooks.run("SessionEnd", "resume", c.hookInput("SessionEnd", map[string]any{"reason": "resume"})); err != nil {
		return err
	}
	c.conversation, c.resumed, c.transcript = conversation, true, transcript
	return c.hooks.run("SessionStart", "resume", c.hookInput("SessionStart", map[string]any{"source": "resume"}))
}

func (c *claude) reply(text string, afterStop bool) error {
	if afterStop {
		if err := c.stop(); err != nil {
			return err
		}
		return c.answer(text)
	}
	if err := c.answer(text); err != nil {
		return err
	}
	return c.stop()
}

func (c *claude) answer(text string) error {
	if err := c.stream(text); err != nil {
		return err
	}
	c.streaming = ""
	return nil
}

func (c *claude) stream(text string) error {
	if c.streaming == "" {
		c.streaming = claudeMessageID()
	}
	if err := appendLines(c.transcript, c.assistantLine(c.streaming, map[string]any{"type": "text", "text": text}, len(text), len(text))); err != nil {
		return err
	}
	c.term.print(text)
	return nil
}

func (c *claude) halt() error {
	c.streaming = ""
	c.term.title(claudeRestingTitle)
	c.reportStatus("state=idle")
	return c.record("user", map[string]any{
		"role":    "user",
		"content": []map[string]any{{"type": "text", "text": "[Request interrupted by user]"}},
	}, map[string]any{"interruptedMessageId": claudeMessageID()})
}

func (c *claude) subagent(text string) error {
	line := c.assistantLine(claudeMessageID(), map[string]any{"type": "text", "text": text}, len(text), len(text))
	line["isSidechain"] = true
	return appendLines(filepath.Join(c.subagentDir(), "agent-"+claudeMessageID()+".jsonl"), line)
}

func (c *claude) deleteSubagentTranscripts() error {
	return os.RemoveAll(c.subagentDir())
}

func (c *claude) subagentDir() string {
	return filepath.Join(strings.TrimSuffix(c.transcript, ".jsonl"), "subagents")
}

func (c *claude) assistantLine(id string, content map[string]any, inputTokens, outputTokens int) map[string]any {
	return c.line("assistant", map[string]any{
		"id":      id,
		"role":    "assistant",
		"model":   c.model,
		"content": []map[string]any{content},
		"usage": map[string]any{
			"input_tokens":                inputTokens,
			"output_tokens":               outputTokens,
			"cache_creation_input_tokens": 0,
			"cache_read_input_tokens":     0,
		},
	})
}

func claudeMessageID() string {
	return "msg_" + strings.ReplaceAll(uuid.NewString(), "-", "")
}

func (c *claude) stop() error {
	return c.stopWith(map[string]any{"stop_hook_active": false})
}

func (c *claude) replyLeavingBackgroundWork(text, task string) error {
	if err := c.answer(text); err != nil {
		return err
	}
	return c.stopWith(map[string]any{
		"stop_hook_active": false,
		"background_tasks": []map[string]string{{"type": "shell", "status": "running", "description": task}},
	})
}

func (c *claude) launchBackground(id, description, command string) error {
	c.background = append(c.background, map[string]string{"id": id, "type": "shell", "status": "running", "description": description, "command": command})
	return c.hooks.run("PostToolUse", "Bash", c.hookInput("PostToolUse", map[string]any{
		"tool_name":     "Bash",
		"tool_input":    map[string]any{"command": command, "description": description, "run_in_background": true},
		"tool_response": map[string]any{"stdout": "", "stderr": "", "interrupted": false, "isImage": false, "noOutputExpected": false, "backgroundTaskId": id},
	}))
}

func (c *claude) stopWith(input map[string]any) error {
	if _, listed := input["background_tasks"]; !listed && len(c.background) > 0 {
		input["background_tasks"] = c.background
	}
	c.term.title(claudeRestingTitle)
	c.reportStatus("state=done")
	stop := c.hookInput("Stop", input)
	err := c.hooks.run("Stop", "", stop)
	c.mod.reportTurnEnd(stop)
	c.mod.turnCompleted(false)
	return err
}

func (c *claude) reportStatus(fields string) {
	if c.terminalReadsStatus {
		c.term.programStatus(fields + ":app=claude-code")
	}
}

func (c *claude) approvalAnnouncement() string {
	if !c.terminalReadsStatus {
		return ""
	}
	reason := base64.StdEncoding.EncodeToString([]byte("Bash: run the migration"))
	return programStatusSequence("state=blocked:kind=permission:app=claude-code:msg=" + reason)
}

func (c *claude) approvalAnswered() {
	c.reportStatus("state=working")
}

func (c *claude) record(kind string, message map[string]any, extra map[string]any) error {
	line := c.line(kind, message)
	for key, value := range extra {
		line[key] = value
	}
	return appendLines(c.transcript, line)
}

func (c *claude) line(kind string, message map[string]any) map[string]any {
	return map[string]any{
		"type":      kind,
		"uuid":      uuid.NewString(),
		"timestamp": now(),
		"sessionId": c.conversation,
		"version":   ClaudeVersion,
		"cwd":       c.cwd,
		"message":   message,
	}
}
