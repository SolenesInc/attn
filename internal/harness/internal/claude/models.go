package claude

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"slices"
	"sync"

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
		Version string  `json:"claude_code_version"`
		Account Account `json:"account"`
	}
	if err := json.Unmarshal(init.Raw, &answer); err != nil {
		return claudeCatalog{}, fmt.Errorf("read Claude Code's initialize answer: %w", err)
	}
	catalog := claudeCatalog{version: answer.Version, account: answer.Account}
	if err := refuseBelowFloor(answer.Version); err != nil {
		return catalog, err
	}
	listed, err := q.SupportedModels()
	if err != nil {
		return catalog, err
	}
	catalog.models = make([]claudeModelInfo, len(listed))
	for i, m := range listed {
		if err := json.Unmarshal(m.Raw, &catalog.models[i]); err != nil {
			return catalog, fmt.Errorf("read Claude Code's model %d: %w", i+1, err)
		}
	}
	catalog.applied, _ = q.Settings()
	return catalog, nil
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
	version string
	account Account
}

// Account is who the initialize answer says the CLI runs as, as sdk.d.ts's AccountInfo names it.
type Account struct {
	Email        string `json:"email"`
	Organization string `json:"organization"`
	TokenSource  string `json:"tokenSource"`
	APIKeySource string `json:"apiKeySource"`
	APIProvider  string `json:"apiProvider"`
}

const (
	firstParty    = "firstParty"
	noCredentials = "none"
)

// SignedIn says the CLI has a way to reach a model: a sign-in, an API key, or a provider other than Anthropic's own,
// which signs in outside Claude Code. Claude Code 2.1.353 with no sign-in and no key answers tokenSource "none", no
// apiKeySource and apiProvider "firstParty".
func (a Account) SignedIn() bool {
	return a.APIProvider != "" && a.APIProvider != firstParty || a.SignsOut() || named(a.APIKeySource)
}

// SignsOut says claude auth logout has a sign-in to end. Claude Code 2.1.353 signed in through claude.ai answers its
// email, organization and subscriptionType with no tokenSource (oma, 2026-12-20); signed in with
// CLAUDE_CODE_OAUTH_TOKEN, it names that tokenSource.
func (a Account) SignsOut() bool {
	return named(a.TokenSource) || a.Email != "" || a.Organization != ""
}

func (a Account) Label() string {
	switch {
	case a.Email != "":
		return a.Email
	case a.Organization != "":
		return a.Organization
	case named(a.APIKeySource):
		return "API key from " + a.APIKeySource
	}
	return ""
}

func named(source string) bool { return source != "" && source != noCredentials }

// Found is what discovery found the last time it ran a CLI: its version and account, or why attn refuses it.
type Found struct {
	Executable string
	Version    string
	Account    Account
	Err        error
}

// Health is the line Health shows for what discovery found: attn's floor and the pinned pair beside the version found,
// or the refusal of a CLI below the floor.
func (f Found) Health() string {
	var old *claudesdk.TooOldError
	switch {
	case errors.As(f.Err, &old):
		return old.Error()
	case f.Version == "":
		return ""
	}
	return fmt.Sprintf("%s is Claude Code %s; attn drives Claude Code %s or newer and verified Claude Code %s with Agent SDK %s", f.Executable, f.Version, claudesdk.Floor, claudesdk.Pinned.CLI, claudesdk.Pinned.SDK)
}

type discoveredCLI struct {
	mu     sync.Mutex
	binary string
	found  Found
}

func (c *discoveredCLI) record(executable, binary string, catalog claudeCatalog, err error) Found {
	found := Found{Executable: executable, Version: catalog.version, Account: catalog.account, Err: err}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.binary, c.found = binary, found
	return found
}

func (c *discoveredCLI) of(executable string) (Found, bool) {
	c.mu.Lock()
	binary, found := c.binary, c.found
	c.mu.Unlock()
	if binary == "" || binary != harness.ExecutableStamp(executable) {
		return Found{}, false
	}
	return found, true
}

func (c *discoveredCLI) healthOf(executable string) string {
	found, ok := c.of(executable)
	if !ok {
		return ""
	}
	return found.Health()
}

type claudeModelDiscoverer struct {
	host harness.Host
	cli  *discoveredCLI
}

func (d claudeModelDiscoverer) DiscoverHarnessModels(ctx context.Context, executable, cwd string) ([]protocol.HarnessModel, error) {
	binary := harness.ExecutableStamp(executable)
	catalog, err := discoverModels(ctx, d.host, executable, cwd)
	d.cli.record(executable, binary, catalog, err)
	if err != nil {
		return nil, err
	}
	return claudeHarnessModels(catalog), nil
}

// CLI is a claude a Claude chat runs, as its last discovery found it.
type CLI struct {
	host  harness.Host
	found *discoveredCLI
}

func NewCLI(host harness.Host) CLI { return CLI{host: host, found: &discoveredCLI{}} }

func (c CLI) Models(ctx context.Context, executable string) (harness.Models, error) {
	return harness.DiscoverModels(ctx, claudeModelDiscoverer{host: c.host, cli: c.found}, executable)
}

// Discover runs discovery on executable again and records what it found.
func (c CLI) Discover(ctx context.Context, executable string) (Found, error) {
	dir, err := os.MkdirTemp("", "attn-model-discovery-")
	if err != nil {
		return Found{}, err
	}
	defer os.RemoveAll(dir)
	binary := harness.ExecutableStamp(executable)
	catalog, err := discoverModels(ctx, c.host, executable, dir)
	return c.found.record(executable, binary, catalog, err), err
}

// Found is what the last discovery of the file executable names now found, if it ran on that file.
func (c CLI) Found(executable string) (Found, bool) { return c.found.of(executable) }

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
