package claude

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os/exec"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/launchenv"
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

func discoverModels(ctx context.Context, host harness.Host, executable, workDir string) (claudeCatalog, error) {
	ctx, cancel := context.WithTimeout(ctx, time.Minute)
	defer cancel()
	cmd := exec.CommandContext(ctx, resolveExecutable(executable),
		"--print", "--output-format", "stream-json", "--input-format", "stream-json", "--verbose",
		"--no-session-persistence", "--strict-mcp-config", "--mcp-config", `{"mcpServers":{}}`,
		"--settings", `{"disableAllHooks":true}`, "--tools", "",
	)
	cmd.Dir = workDir
	user := harness.UserEnv(host)
	cmd.Env = claudeHeadlessEnv.Environment(user)
	for _, name := range []string{"CLAUDE_CONFIG_DIR", "CLAUDE_CODE_OAUTH_TOKEN"} {
		if value := launchenv.Lookup(user, name); value != "" {
			cmd.Env = append(cmd.Env, name+"="+value)
		}
	}
	cmd.Stderr = io.Discard
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return claudeCatalog{}, fmt.Errorf("claude model discovery stdout: %w", err)
	}
	defer stdout.Close()
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return claudeCatalog{}, fmt.Errorf("claude model discovery stdin: %w", err)
	}
	defer stdin.Close()
	cmd.Cancel = func() error {
		_ = stdout.Close()
		return cmd.Process.Signal(syscall.SIGTERM)
	}
	cmd.WaitDelay = claudeDiscoveryExitLimit
	if err := cmd.Start(); err != nil {
		return claudeCatalog{}, fmt.Errorf("start Claude model discovery: %w", err)
	}
	defer func() {
		_ = stdin.Close()
		cancel()
		if host == nil || !host.Life().Go("claudeModelDiscoveryWait", func() { _ = cmd.Wait() }) {
			_ = cmd.Wait()
		}
	}()
	encoder, decoder := json.NewEncoder(stdin), json.NewDecoder(stdout)
	if err := encoder.Encode(discoveryRequest(claudeCatalogRequest, "initialize")); err != nil {
		return claudeCatalog{}, fmt.Errorf("initialize Claude model discovery: %w", err)
	}
	models, err := readClaudeModels(decoder, claudeCatalogRequest)
	if err != nil {
		if ctx.Err() != nil {
			return claudeCatalog{}, fmt.Errorf("claude model discovery: %w", ctx.Err())
		}
		return claudeCatalog{}, err
	}
	catalog := claudeCatalog{models: models}
	if err := encoder.Encode(discoveryRequest(claudeSettingsRequest, "get_settings")); err == nil {
		catalog.applied, _ = readClaudeApplied(decoder, claudeSettingsRequest)
	}
	return catalog, nil
}

const (
	claudeCatalogRequest  = "attn-model-discovery"
	claudeSettingsRequest = "attn-model-default"
)

func discoveryRequest(id, subtype string) map[string]any {
	return map[string]any{"type": "control_request", "request_id": id, "request": map[string]string{"subtype": subtype}}
}

type claudeCatalog struct {
	models  []claudeModelInfo
	applied claudeApplied
}

type claudeApplied struct {
	Model  string `json:"model"`
	Effort string `json:"effort"`
}

const claudeDiscoveryExitLimit = 5 * time.Second

func readClaudeModels(decoder *json.Decoder, requestID string) ([]claudeModelInfo, error) {
	for {
		var message struct {
			Type     string `json:"type"`
			Response struct {
				Subtype   string `json:"subtype"`
				RequestID string `json:"request_id"`
				Response  struct {
					Models *[]claudeModelInfo `json:"models"`
				} `json:"response"`
			} `json:"response"`
		}
		if err := decoder.Decode(&message); err != nil {
			return nil, fmt.Errorf("read Claude model catalog: %w", err)
		}
		if message.Type != "control_response" || message.Response.RequestID != requestID {
			continue
		}
		if message.Response.Subtype != "success" {
			return nil, errors.New("claude model discovery initialization failed")
		}
		if message.Response.Response.Models == nil {
			return nil, errors.New("claude initialization did not supply a model catalog")
		}
		models := *message.Response.Response.Models
		for _, model := range models {
			if strings.TrimSpace(model.Value) == "" {
				return nil, errors.New("claude model catalog contains a missing model ID")
			}
		}
		return models, nil
	}
}

func readClaudeApplied(decoder *json.Decoder, requestID string) (claudeApplied, error) {
	for {
		var message struct {
			Type     string `json:"type"`
			Response struct {
				Subtype   string `json:"subtype"`
				RequestID string `json:"request_id"`
				Response  struct {
					Applied claudeApplied `json:"applied"`
				} `json:"response"`
			} `json:"response"`
		}
		if err := decoder.Decode(&message); err != nil {
			return claudeApplied{}, err
		}
		if message.Type != "control_response" || message.Response.RequestID != requestID {
			continue
		}
		if message.Response.Subtype != "success" {
			return claudeApplied{}, errors.New("claude did not report its settings")
		}
		return message.Response.Response.Applied, nil
	}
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
