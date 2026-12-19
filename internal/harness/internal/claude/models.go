package claude

import (
	"context"
	"encoding/json"
	"fmt"
	"slices"

	"golang.org/x/mod/semver"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

type claudeModelInfo struct {
	Value                 string   `json:"value"`
	ResolvedModel         string   `json:"resolvedModel,omitempty"`
	DisplayName           string   `json:"displayName"`
	Description           string   `json:"description"`
	SupportsEffort        *bool    `json:"supportsEffort,omitempty"`
	SupportedEffortLevels []string `json:"supportedEffortLevels,omitempty"`
}

func discoverModels(ctx context.Context, host harness.Host, executable, dir string) (claudeCatalog, error) {
	warm, err := query.Startup(ctx, query.StartupParams{Options: claudesdk.Options{
		PathToClaudeCodeExecutable: claudesdk.Value(resolveExecutable(executable)),
		Cwd:                        claudesdk.Value(dir),
		Env:                        Identity(harness.UserEnv(host)),
		StrictMcpConfig:            claudesdk.Value(true),
		McpServers:                 claudesdk.Value(claudesdk.Record[claudesdk.McpServerConfig]{}),
		Tools:                      claudesdk.Value(claudesdk.ToolNames()),
		PersistSession:             claudesdk.Value(false),
		Settings:                   claudesdk.Value(claudesdk.SettingsOption(`{"disableAllHooks":true}`)),
	}})
	if err != nil {
		return claudeCatalog{}, err
	}
	prompts := make(chan claudesdk.UserMessage)
	defer close(prompts)
	defer warm.Close()
	q := warm.Query(query.Messages(prompts))
	init, err := q.InitializationResult()
	if err != nil {
		return claudeCatalog{}, err
	}
	var answer struct {
		Version string `json:"claude_code_version"`
	}
	if err := json.Unmarshal(init.Raw, &answer); err != nil {
		return claudeCatalog{}, fmt.Errorf("read Claude Code's initialize answer: %w", err)
	}
	if err := refuseBelowFloor(answer.Version); err != nil {
		return claudeCatalog{}, err
	}
	listed, err := q.SupportedModels()
	if err != nil {
		return claudeCatalog{}, err
	}
	models := make([]claudeModelInfo, len(listed))
	for i, m := range listed {
		if err := json.Unmarshal(m.Raw, &models[i]); err != nil {
			return claudeCatalog{}, fmt.Errorf("read Claude Code's model %d: %w", i+1, err)
		}
	}
	applied, _ := q.Settings()
	return claudeCatalog{models: models, applied: applied}, nil
}

func refuseBelowFloor(version string) error {
	if semver.Compare("v"+version, "v"+claudesdk.Floor) >= 0 {
		return nil
	}
	if version == "" {
		version = "of unknown version"
	}
	return &claudesdk.TooOldError{Found: version, Floor: claudesdk.Floor}
}

type claudeCatalog struct {
	models  []claudeModelInfo
	applied claudesdk.AppliedSettings
}

type claudeModelDiscoverer struct {
	host harness.Host
}

func (d claudeModelDiscoverer) DiscoverHarnessModels(ctx context.Context, executable, cwd string) ([]protocol.HarnessModel, error) {
	catalog, err := discoverModels(ctx, d.host, executable, cwd)
	if err != nil {
		return nil, err
	}
	return claudeHarnessModels(catalog), nil
}

const claudeRecommendedAlias = "default"

func claudeHarnessModels(catalog claudeCatalog) []protocol.HarnessModel {
	result := make([]protocol.HarnessModel, 0, len(catalog.models))
	for _, m := range catalog.models {
		support := protocol.ModelCapabilitySupportUnknown
		if m.SupportsEffort != nil {
			if *m.SupportsEffort {
				support = protocol.ModelCapabilitySupportSupported
			} else {
				support = protocol.ModelCapabilitySupportUnsupported
			}
		}
		if len(m.SupportedEffortLevels) > 0 {
			support = protocol.ModelCapabilitySupportSupported
		}
		model := protocol.HarnessModel{Harness: "claude", ID: m.Value, Name: m.DisplayName, Description: m.Description, EffortSupport: support, EffortLevels: append([]string{}, m.SupportedEffortLevels...), Access: protocol.ModelCapabilitySupportUnknown}
		if effort := catalog.applied.Effort; effort != "" && support != protocol.ModelCapabilitySupportUnsupported && (len(model.EffortLevels) == 0 || slices.Contains(model.EffortLevels, effort)) {
			model.DefaultEffort = protocol.Ptr(effort)
		}
		result = append(result, model)
	}
	named := func(resolved string) int {
		return slices.IndexFunc(catalog.models, func(m claudeModelInfo) bool {
			return resolved != "" && m.ResolvedModel == resolved && m.Value != claudeRecommendedAlias
		})
	}
	for i, m := range catalog.models {
		if m.Value != claudeRecommendedAlias {
			continue
		}
		if target := named(m.ResolvedModel); target >= 0 {
			result[i].AliasOf = protocol.Ptr(catalog.models[target].Value)
		}
	}
	runs := named(catalog.applied.Model)
	if runs < 0 {
		runs = slices.IndexFunc(catalog.models, func(m claudeModelInfo) bool {
			return catalog.applied.Model != "" && m.ResolvedModel == catalog.applied.Model
		})
	}
	if runs >= 0 {
		result[runs].Default = protocol.Ptr(true)
	}
	return result
}
