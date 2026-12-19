package fakeagent

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"strings"
)

var claudeQueryFlags = flagSpec{values: map[string]bool{"--output-format": true, "--input-format": true, "--mcp-config": true}}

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
				system = claudeText(message.Request.SystemPrompt)
				answer = map[string]any{"models": ClaudeModels, "claude_code_version": ClaudeVersion}
			case "get_settings":
				if control, err := dialControl(cfg, nil); err == nil {
					_ = control.start().call(context.Background(), methodModelDiscovery, struct{}{}, nil)
				}
				answer = map[string]any{"applied": map[string]string{"model": ClaudeDefaultModel + "-1", "effort": ClaudeDefaultEffort}}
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

func claudeIdle() map[string]any {
	return map[string]any{"type": "system", "subtype": "session_state_changed", "state": "idle", "sdk_host_only": true}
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
		} else if json.Unmarshal(part, &block) == nil {
			texts = append(texts, block.Text)
		}
	}
	return strings.Join(texts, "\n")
}
