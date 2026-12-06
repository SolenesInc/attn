package claude

import (
	"context"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/setting"
)

func (h claudeHarness) Launch(_ context.Context, req harness.LaunchRequest) (harness.Command, error) {
	configured, executable := "", claudeExplicitExecutable(req)
	if executable == "" {
		configured = strings.TrimSpace(h.host.Setting(setting.Executable.For(h.Facts().ID)))
		executable = configured
	}
	if err := h.settleFolderTrust(req); err != nil {
		return harness.Command{}, err
	}
	var tools *harness.AgentTools
	if served, ok := h.host.TerminalTools(req.Terminal); ok {
		tools = &harness.AgentTools{URL: served.URL, Credential: served.Credential}
	}
	pluginMCP := h.host.PluginMCPServers()
	mod, err := h.mod.forLaunch(req.Terminal)
	if err != nil {
		return harness.Command{}, fmt.Errorf("launch %s: %w", h.Facts().ID, err)
	}
	command, err := h.directCommand(req, executable, tools, pluginMCP, mod)
	if err != nil {
		return harness.Command{}, fmt.Errorf("prepare %s launch: %w", h.Facts().ID, err)
	}
	command.Executable = configured
	command.TitleSignals = h.Facts().Signals.Titles
	return command, nil
}

func claudeExplicitExecutable(req harness.LaunchRequest) string {
	if !req.Unattended.IsZero() {
		return req.Unattended.Executable
	}
	return req.Executable
}

func (h claudeHarness) directCommand(req harness.LaunchRequest, explicit string, tools *harness.AgentTools, pluginMCP []harness.MCPServer, mod claudeModSpec) (harness.Command, error) {
	facts := h.Facts()
	req = req.Normalize(facts)
	req.Guidance.AgentTools = tools != nil
	if err := prepareLaunch(req); err != nil {
		return harness.Command{}, fmt.Errorf("prepare %s: %w", claudeID, err)
	}
	hookSettings := ""
	if facts.Signals.ReportsTools {
		hookSettings = generateHooksConfig(req, h.host.DaemonSocket(), launchenv.ActiveAttnExecutable(), tools != nil)
	}
	executable := explicit
	if executable == "" {
		executable = claudeDefaultExecutable
	}
	return harness.DirectCommand(claudeExecutableEnvVar, explicit, buildArgs(executable, req, hookSettings, tools, pluginMCP, mod), buildEnv(req, tools, mod)), nil
}
