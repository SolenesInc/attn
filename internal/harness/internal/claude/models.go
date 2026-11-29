package claude

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os/exec"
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

func discoverModels(ctx context.Context, host harness.Host, executable, workDir string) ([]claudeModelInfo, error) {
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
		return nil, fmt.Errorf("claude model discovery stdout: %w", err)
	}
	defer stdout.Close()
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return nil, fmt.Errorf("claude model discovery stdin: %w", err)
	}
	defer stdin.Close()
	cmd.Cancel = func() error {
		_ = stdout.Close()
		return cmd.Process.Signal(syscall.SIGTERM)
	}
	cmd.WaitDelay = claudeDiscoveryExitLimit
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("start Claude model discovery: %w", err)
	}
	defer func() {
		_ = stdin.Close()
		cancel()
		if host == nil || !host.Life().Go("claudeModelDiscoveryWait", func() { _ = cmd.Wait() }) {
			_ = cmd.Wait()
		}
	}()
	const requestID = "attn-model-discovery"
	request := map[string]any{
		"type": "control_request", "request_id": requestID,
		"request": map[string]string{"subtype": "initialize"},
	}
	if err := json.NewEncoder(stdin).Encode(request); err != nil {
		return nil, fmt.Errorf("initialize Claude model discovery: %w", err)
	}
	models, err := readClaudeModels(stdout, requestID)
	if err != nil && ctx.Err() != nil {
		return nil, fmt.Errorf("claude model discovery: %w", ctx.Err())
	}
	return models, err
}

const claudeDiscoveryExitLimit = 5 * time.Second

func readClaudeModels(reader io.Reader, requestID string) ([]claudeModelInfo, error) {
	decoder := json.NewDecoder(reader)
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

type claudeModelDiscoverer struct {
	host harness.Host
}

func (d claudeModelDiscoverer) DiscoverHarnessModels(ctx context.Context, executable, cwd string) ([]protocol.HarnessModel, error) {
	catalog, err := discoverModels(ctx, d.host, executable, cwd)
	if err != nil {
		return nil, err
	}
	result := make([]protocol.HarnessModel, 0, len(catalog))
	for _, m := range catalog {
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
		result = append(result, protocol.HarnessModel{Harness: "claude", ID: m.Value, Name: m.DisplayName, Description: m.Description, EffortSupport: support, EffortLevels: append([]string{}, m.SupportedEffortLevels...), Access: protocol.ModelCapabilitySupportUnknown})
	}
	return result, nil
}
