package fakeagent

import (
	"cmp"
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

type ClaudeModel struct {
	Value                 string   `json:"value"`
	ResolvedModel         string   `json:"resolvedModel,omitempty"`
	DisplayName           string   `json:"displayName,omitempty"`
	SupportsEffort        bool     `json:"supportsEffort"`
	SupportedEffortLevels []string `json:"supportedEffortLevels,omitempty"`
}

var ClaudeModels = []ClaudeModel{
	{Value: "default", ResolvedModel: "claude-sonnet-fake", SupportsEffort: true, SupportedEffortLevels: []string{"low", "medium", "high", "max"}},
	{Value: "opus", ResolvedModel: "claude-opus-fake", SupportsEffort: true, SupportedEffortLevels: []string{"low", "medium", "high", "max"}},
	{Value: "sonnet", ResolvedModel: "claude-sonnet-fake", SupportsEffort: true, SupportedEffortLevels: []string{"medium", "high"}},
	{Value: "haiku", ResolvedModel: "claude-haiku-fake"},
}

// claudeModelsFile, beside the stand-in's programs, holds the models that a stand-in claude lists instead of ClaudeModels.
// While it holds no JSON, a claude asked for its models exits, and one in a chat lists ClaudeModels.
const claudeModelsFile = "claude-models.json"

func listedClaudeModels() ([]ClaudeModel, error) {
	written, err := os.ReadFile(filepath.Join(programDir(), claudeModelsFile))
	if os.IsNotExist(err) {
		return ClaudeModels, nil
	}
	if err != nil {
		return nil, err
	}
	var models []ClaudeModel
	err = json.Unmarshal(written, &models)
	return models, err
}

// ClaudeExactModels is ClaudeModels without "default", which runs a version that another entry names too.
func ClaudeExactModels() []ClaudeModel { return ClaudeModels[1:] }

// ClaudeDefaultModel is what the fake Claude runs with no --model, as if its settings named it
// over the account's recommendation, claude-sonnet-fake.
const (
	ClaudeDefaultModel  = "claude-opus-fake"
	ClaudeDefaultEffort = "high"
)

// modelInClaudeSettings is the model that the user's settings.json names, or none.
func modelInClaudeSettings(cfg config) string {
	var settings struct {
		Model string `json:"model"`
	}
	raw, err := os.ReadFile(filepath.Join(cfg.ToolHome, ".claude", "settings.json"))
	if err != nil || json.Unmarshal(raw, &settings) != nil {
		return ""
	}
	return settings.Model
}

func modelClaudeRunsUnasked(cfg config) string {
	return cmp.Or(modelInClaudeSettings(cfg), ClaudeDefaultModel)
}

// claudeModels lists the model that the user's settings name too, by its version and its variant, such as
// claude-fable-fake[1m].
func claudeModels(cfg config) ([]ClaudeModel, error) {
	listed, err := listedClaudeModels()
	model := modelInClaudeSettings(cfg)
	if err != nil || model == "" || slices.ContainsFunc(listed, func(m ClaudeModel) bool { return m.ResolvedModel == model }) {
		return listed, err
	}
	named := ClaudeModel{Value: model, ResolvedModel: reportedByClaude(model), DisplayName: "Fable Fake"}
	return append(slices.Clone(listed), named), nil
}

// reportedByClaude is what the CLI calls a model that it runs: Claude Code 2.1.358 leaves out the variant that it lists.
func reportedByClaude(model string) string {
	version, _, _ := strings.Cut(model, "[")
	return version
}

const methodModelDiscovery = "model_discovery"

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
