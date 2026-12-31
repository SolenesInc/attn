package fakeagent

import (
	"bufio"
	"context"
	_ "embed"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

var claudeQueryFlags = flagSpec{values: map[string]bool{"--output-format": true, "--input-format": true, "--mcp-config": true, "--resume": true, "--resume-session-at": true}}

// claudeQuery serves claude started as the SDK starts it when no recording is set to play: it answers each control
// request, answers the user message through the test as a headless task, and exits once stdin ends.
func claudeQuery(cfg config) int {
	args := claudeQueryFlags.parse(os.Args[1:])
	run := headlessRun{harness: Claude, model: args.value("--model"), effort: args.value("--effort")}
	if args.has("--mcp-config") {
		run.refusal = "claude with MCP tool servers"
	}
	structured := args.has("--json-schema")
	run.answer = func(text string) error {
		result := claudeResult(false, text)
		if structured {
			if !json.Valid([]byte(text)) {
				return fmt.Errorf("claude --json-schema answer is not JSON: %q", text)
			}
			result["structured_output"] = json.RawMessage(text)
		}
		return printJSONLines(claudeInit(run.model), result, claudeIdle())
	}
	run.fail = func(message string) {
		_ = printJSONLines(claudeInit(run.model), claudeResult(true, message), claudeIdle())
	}
	var system string
	code := 0
	input := bufio.NewReader(os.Stdin)
	for {
		line, err := input.ReadBytes('\n')
		if err != nil {
			return code
		}
		var message struct {
			Type      string `json:"type"`
			RequestID string `json:"request_id"`
			Request   struct {
				Subtype      string          `json:"subtype"`
				SystemPrompt json.RawMessage `json:"systemPrompt"`
			} `json:"request"`
			Message struct {
				Content json.RawMessage `json:"content"`
			} `json:"message"`
		}
		if err := json.Unmarshal(line, &message); err != nil {
			fmt.Fprintf(os.Stderr, "fake claude: %q is not JSON\n", line)
			return 1
		}
		switch message.Type {
		case "control_request":
			answer := map[string]any{}
			switch message.Request.Subtype {
			case "initialize":
				if !args.has("--no-session-persistence") {
					return claudeChat(cfg, args, input, line)
				}
				system = claudeText(message.Request.SystemPrompt)
				models, err := claudeModels(cfg)
				if err != nil {
					fmt.Fprintln(os.Stderr, "fake claude:", err)
					return 1
				}
				answer = map[string]any{"models": models, "claude_code_version": ClaudeVersion, "account": claudeAccount(cfg)}
			case "get_settings":
				if control, err := dialControl(cfg, nil); err == nil {
					_ = control.start().call(context.Background(), methodModelDiscovery, struct{}{}, nil)
				}
				answer = map[string]any{"applied": map[string]string{"model": reportedByClaude(modelClaudeRunsUnasked(cfg)), "effort": ClaudeDefaultEffort}}
			}
			if err := printJSONLines(map[string]any{"type": "control_response", "response": map[string]any{
				"subtype": "success", "request_id": message.RequestID, "response": answer,
			}}); err != nil {
				return 1
			}
		case "user":
			run.prompt = joinSystemPrompt(system, claudeText(message.Message.Content))
			code = run.serve(cfg)
		}
	}
}

// ClaudeAccount and ClaudeOrganization are the email and organization a signed-in stand-in claude answers initialize
// with. sdk-parity account-answers signs the CLI it records in under them.
const (
	ClaudeAccount      = "ada@example.com"
	ClaudeOrganization = ClaudeAccount + "'s Organization"
)

// The sign-ins journals/claude.accounts.json holds an account for.
const (
	SignedInThroughClaudeAI = "claude.ai"
	SignedOutWithNoKey      = "signed-out"
)

// ClaudeAccounts is journals/claude.accounts.json: the account the CLI it names answered initialize with, by sign-in,
// as go run ./scripts/sdk-parity account-answers recorded it.
type ClaudeAccounts struct {
	CLI      string                     `json:"cli"`
	Accounts map[string]json.RawMessage `json:"accounts"`
}

//go:embed journals/claude.accounts.json
var recordedClaudeAccounts []byte

func RecordedClaudeAccounts() ClaudeAccounts {
	var recorded ClaudeAccounts
	if err := json.Unmarshal(recordedClaudeAccounts, &recorded); err != nil {
		panic("journals/claude.accounts.json: " + err.Error())
	}
	return recorded
}

const claudeSignedOut = "claude-signed-out"

func claudeAccount(cfg config) json.RawMessage {
	if _, err := os.Stat(filepath.Join(cfg.Bin, claudeSignedOut)); err == nil {
		return RecordedClaudeAccounts().Accounts[SignedOutWithNoKey]
	}
	return RecordedClaudeAccounts().Accounts[SignedInThroughClaudeAI]
}

// claudeUsedWeek holds the seven_day window of the stand-in's account, once a test wrote it.
const claudeUsedWeek = "claude-used-week.json"

// claudeUsage is what Claude Code 2.1.358 answers get_usage on a subscription, and on an account without plan limits
// while no test wrote a week.
func claudeUsage(cfg config) map[string]any {
	week, err := os.ReadFile(filepath.Join(cfg.Bin, claudeUsedWeek))
	if err != nil {
		return map[string]any{"rate_limits_available": false, "rate_limits": nil}
	}
	return map[string]any{"rate_limits_available": true, "rate_limits": map[string]any{"five_hour": nil, "seven_day": json.RawMessage(week)}}
}

// claudeCompactsAt holds the tokens at which the stand-in's account compacts, once a test wrote it.
const claudeCompactsAt = "claude-compacts-at.json"

// claudeContextUsage is what Claude Code 2.1.358 answers get_context_usage of where it compacts: 967,000 of its window
// until the model answers the process, also for an account it then compacts sooner (probe on 2026-12-31).
func claudeContextUsage(cfg config, answered bool) map[string]any {
	at := json.RawMessage("967000")
	if set, err := os.ReadFile(filepath.Join(cfg.Bin, claudeCompactsAt)); err == nil && answered {
		at = set
	}
	return map[string]any{"rawMaxTokens": ClaudeContextWindow, "autoCompactThreshold": at, "isAutoCompactEnabled": true}
}

// claudeAuth is claude auth login and logout: each flips whether the stand-in is signed in.
func claudeAuth(cfg config, args []string) int {
	marker := filepath.Join(cfg.Bin, claudeSignedOut)
	var err error
	switch {
	case slices.Equal(args, []string{"auth", "login"}):
		if err = os.Remove(marker); os.IsNotExist(err) {
			err = nil
		}
	case slices.Equal(args, []string{"auth", "logout"}):
		err = os.WriteFile(marker, nil, 0o600)
	default:
		fmt.Fprintf(os.Stderr, "fake claude: no auth command %q\n", args)
		return 1
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "fake claude:", err)
		return 1
	}
	return 0
}

func claudeIdle() map[string]any {
	return map[string]any{"type": "system", "subtype": "session_state_changed", "state": "idle", "sdk_host_only": true}
}

// claudeImages is the base64 data of a user message's image blocks.
func claudeImages(raw json.RawMessage) []string {
	var blocks []struct {
		Type   string `json:"type"`
		Source struct {
			Data string `json:"data"`
		} `json:"source"`
	}
	_ = json.Unmarshal(raw, &blocks)
	var images []string
	for _, block := range blocks {
		if block.Type == "image" {
			images = append(images, block.Source.Data)
		}
	}
	return images
}

// claudeText reads a system prompt or a message's content, either a string or a list of text blocks or strings.
func claudeText(raw json.RawMessage) string {
	var text string
	if json.Unmarshal(raw, &text) == nil {
		return text
	}
	var parts []json.RawMessage
	_ = json.Unmarshal(raw, &parts)
	var texts []string
	for _, part := range parts {
		var block struct {
			Text string `json:"text"`
		}
		if json.Unmarshal(part, &text) == nil {
			texts = append(texts, text)
		} else if json.Unmarshal(part, &block) == nil && block.Text != "" {
			texts = append(texts, block.Text)
		}
	}
	return strings.Join(texts, "\n")
}
