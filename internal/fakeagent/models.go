package fakeagent

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
)

type ClaudeModel struct {
	Value                 string   `json:"value"`
	ResolvedModel         string   `json:"resolvedModel,omitempty"`
	SupportsEffort        bool     `json:"supportsEffort"`
	SupportedEffortLevels []string `json:"supportedEffortLevels,omitempty"`
}

var ClaudeModels = []ClaudeModel{
	{Value: "default", ResolvedModel: "claude-sonnet-fake-1", SupportsEffort: true, SupportedEffortLevels: []string{"low", "medium", "high", "max"}},
	{Value: "claude-opus-fake", ResolvedModel: "claude-opus-fake-1", SupportsEffort: true, SupportedEffortLevels: []string{"low", "medium", "high", "max"}},
	{Value: "claude-sonnet-fake", ResolvedModel: "claude-sonnet-fake-1", SupportsEffort: true, SupportedEffortLevels: []string{"medium", "high"}},
	{Value: "claude-haiku-fake", ResolvedModel: "claude-haiku-fake-1"},
}

// ClaudeDefaultModel is what the fake Claude runs with no --model, as if its settings named it
// over the account's recommendation, claude-sonnet-fake.
const (
	ClaudeDefaultModel  = "claude-opus-fake"
	ClaudeDefaultEffort = "high"
)

const methodModelDiscovery = "model_discovery"

func claudeModelDiscovery(cfg config) int {
	if control, err := dialControl(cfg, nil); err == nil {
		_ = control.start().call(context.Background(), methodModelDiscovery, struct{}{}, nil)
	}
	reader := bufio.NewReader(os.Stdin)
	for {
		line, err := reader.ReadBytes('\n')
		if err != nil {
			if err == io.EOF {
				return 0
			}
			fmt.Fprintf(os.Stderr, "fake claude: read a control request: %v\n", err)
			return 1
		}
		var request struct {
			Type      string `json:"type"`
			RequestID string `json:"request_id"`
			Request   struct {
				Subtype string `json:"subtype"`
			} `json:"request"`
		}
		if err := json.Unmarshal(line, &request); err != nil || request.Type != "control_request" {
			fmt.Fprintf(os.Stderr, "fake claude: want a control request, got %q\n", line)
			return 1
		}
		answer := map[string]any{"models": ClaudeModels}
		if request.Request.Subtype == "get_settings" {
			answer = map[string]any{"applied": map[string]string{"model": ClaudeDefaultModel + "-1", "effort": ClaudeDefaultEffort}}
		}
		if err := printJSONLines(map[string]any{"type": "control_response", "response": map[string]any{
			"subtype": "success", "request_id": request.RequestID, "response": answer,
		}}); err != nil {
			return 1
		}
	}
}

const (
	CodexDefaultEffort = "medium"
	CodexDefaultModel  = "gpt-6.1-terra"
)

func codexModelDiscovery() int {
	decoder := json.NewDecoder(os.Stdin)
	encoder := json.NewEncoder(os.Stdout)
	for {
		var request struct {
			ID     *int   `json:"id"`
			Method string `json:"method"`
		}
		if err := decoder.Decode(&request); err != nil {
			if err == io.EOF {
				return 0
			}
			return 1
		}
		if request.ID == nil {
			continue
		}
		var result any = map[string]any{}
		if request.Method == "model/list" {
			models := []any{}
			for _, id := range []string{"gpt-6.1-sol", "gpt-6.1-terra", "gpt-6-astra", "gpt-6-sol", "gpt-6-luna", "gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna"} {
				efforts := []any{}
				for _, effort := range []string{"low", "medium", "high", "xhigh", "max", "ultra"} {
					efforts = append(efforts, map[string]string{"reasoningEffort": effort})
				}
				models = append(models, map[string]any{"id": id, "model": id, "displayName": id, "supportedReasoningEfforts": efforts, "defaultReasoningEffort": CodexDefaultEffort, "isDefault": id == CodexDefaultModel})
			}
			result = map[string]any{"data": models, "nextCursor": nil}
		}
		if err := encoder.Encode(map[string]any{"id": *request.ID, "result": result}); err != nil {
			return 1
		}
	}
}
