package streamjson

import (
	"context"
	"encoding/json"
	"errors"
	"math/rand/v2"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/hooks"
	"github.com/victorarias/attn/internal/launchenv"
)

const (
	credentialHeader   = "Bearer ${" + harness.AgentCredentialEnv + "}"
	systemPromptPreset = "claude_code"
	chatTitle          = "attn chat"
)

var disallowedTools = []string{"AskUserQuestion"}

var inheritedEnvSDKAdds = []string{"NoDefaultCurrentDirectoryInExePath=1"}

func (m *mapper) Spawn(ctx context.Context, s chat.Spawning) (chat.Spawn, error) {
	head, err := m.c.Log().Head(ctx)
	if err != nil {
		return chat.Spawn{}, err
	}
	o, runs, instrVersion, err := m.options(s, head.AgentSession)
	if err != nil {
		return chat.Spawn{}, err
	}
	l, err := claudesdk.PrepareStartup(o, nil)
	if err != nil {
		return chat.Spawn{}, err
	}
	var w writes
	core := claudesdk.Begin(l, claudesdk.Beginning{At: m.now(), Seed: rand.Uint64(), Startup: true}, &w)
	state, err := saved{Core: core, Model: runs}.encode()
	if err != nil {
		return chat.Spawn{}, err
	}
	applied := &chatlog.Applied{
		Agent:                 s.Agent,
		Harness:               m.h.def.ID(),
		Model:                 runs.ID,
		Effort:                runs.Effort,
		InstructionsVersion:   instrVersion,
		Instructed:            true,
		InstructionsInSession: true,
		ToolsHash:             s.Desired.ToolsHash,
		DesiredGen:            s.DesiredGen,
		AgentMode:             o.PermissionMode.Or(""),
		Shows:                 s.Desired.Shows,
	}
	return chat.Spawn{Argv: append([]string{l.Command}, l.Args...), Env: l.Env, Dir: l.Dir, Out: w.lines, State: state, Applied: applied}, nil
}

func (m *mapper) options(s chat.Spawning, session string) (claudesdk.Options, model, int, error) {
	def := m.h.def
	executable, err := m.h.host.Executable(def.ID(), harness.Chat, def.Executable, "")
	if err != nil {
		return claudesdk.Options{}, model{}, 0, err
	}
	tools := m.c.Tools(s.Desired.Shows)
	offered := tools.HasAttn()
	inAttn := launchenv.Agent{Name: string(def.ID()), Caller: string(harness.ChatAnchor(m.c.ID())), Attn: launchenv.ActiveAttnExecutable(), Routing: m.h.host.SpawnRoutingEnv()}
	if offered {
		inAttn.Own = []string{harness.AgentCredentialEnv + "=" + tools.Attn.Credential}
	}
	o := claudesdk.Options{
		PathToClaudeCodeExecutable:      claudesdk.Value(executable),
		Env:                             append(claude.Identity(inAttn.Env(launchenv.MergeEnvironment(m.h.host.LoginEnv(), def.ExtraEnv(m.h.host.Setting, tools.Attn)))), inheritedEnvSDKAdds...),
		CanUseTool:                      chatAnswersEveryCall,
		AllowDangerouslySkipPermissions: claudesdk.Value(true),
		DisallowedTools:                 claudesdk.Value(disallowedTools),
		IncludePartialMessages:          claudesdk.Value(true),
		Settings:                        claudesdk.Value(chatSettings(tools.LaunchMap)),
	}
	if s.Dir != "" {
		o.Cwd = claudesdk.Value(s.Dir)
	}
	o.PermissionMode = claudesdk.Value(def.Modes[def.PermissionMode(s.Desired.PermissionMode)])
	prompt := claudesdk.SystemPrompt{
		Type:   claudesdk.SystemPromptPreset,
		Preset: systemPromptPreset,
	}
	text, instrVersion := m.h.host.Sessions().Instructions(m.c.ID(), offered, tools.LaunchMap, s.Desired.Shows)
	if instrVersion != 0 {
		prompt.Snapshot = claudesdk.Value(false)
	}
	if text != "" {
		prompt.Append = claudesdk.Value(text)
	}
	o.SystemPrompt = claudesdk.Value(prompt)
	mcpServers, err := m.mcpServers(tools)
	if err != nil {
		return claudesdk.Options{}, model{}, 0, err
	}
	if offered {
		o.AllowedTools = claudesdk.Value(def.ApprovedTools())
	}
	if len(mcpServers) > 0 {
		o.McpServers = claudesdk.Value(mcpServers)
	}
	var runs model
	if s.Desired.Harness == def.ID() {
		runs = setModel(&o, s.Desired)
	}
	if session != "" {
		o.Resume = claudesdk.Value(session)
	} else {
		o.Title = claudesdk.Value(chatTitle)
	}
	return o, runs, instrVersion, nil
}

func chatSettings(launchMap string) claudesdk.SettingsOption {
	settings, _ := json.Marshal(struct {
		IdleCompaction bool                         `json:"idleCompaction"`
		Hooks          map[string][]hooks.HookEntry `json:"hooks,omitempty"`
	}{Hooks: hooks.ForSubagents(launchMap)})
	return settings
}

func (m *mapper) mcpServers(tools chat.Tools) (claudesdk.Record[claudesdk.McpServerConfig], error) {
	var servers claudesdk.Record[claudesdk.McpServerConfig]
	if tools.Attn != nil {
		server, err := json.Marshal(map[string]any{"type": "http", "url": tools.Attn.URL, "headers": map[string]string{"Authorization": credentialHeader}})
		if err != nil {
			return nil, err
		}
		servers = append(servers, claudesdk.Field[claudesdk.McpServerConfig]{Key: tools.Attn.Name, Value: claudesdk.McpServerConfig{JSON: server}})
	}
	for _, srv := range tools.Plugins {
		var raw []byte
		var err error
		if srv.URL != "" {
			raw, err = json.Marshal(struct {
				Type    string            `json:"type"`
				URL     string            `json:"url"`
				Headers map[string]string `json:"headers,omitempty"`
			}{Type: "http", URL: srv.URL, Headers: srv.Headers})
		} else {
			raw, err = json.Marshal(struct {
				Type    string            `json:"type"`
				Command string            `json:"command"`
				Args    []string          `json:"args,omitempty"`
				Env     map[string]string `json:"env,omitempty"`
			}{Type: "stdio", Command: srv.Command, Args: srv.Args, Env: srv.Env})
		}
		if err != nil {
			return nil, err
		}
		servers = append(servers, claudesdk.Field[claudesdk.McpServerConfig]{Key: srv.Name, Value: claudesdk.McpServerConfig{JSON: raw}})
	}
	return servers, nil
}

func setModel(o *claudesdk.Options, desired chatlog.Desired) model {
	if desired.Model != "" {
		o.Model = claudesdk.Value(desired.Model)
	}
	if desired.Effort != "" {
		o.Effort = claudesdk.Value(desired.Effort)
	}
	return model{ID: desired.Model, Effort: desired.Effort}
}

var errChatAnswersCalls = errors.New("a chat answers can_use_tool in its mapper")

func chatAnswersEveryCall(context.Context, string, json.RawMessage, claudesdk.ToolPermissionOptions) (*claudesdk.PermissionResult, error) {
	return nil, errChatAnswersCalls
}

type writes struct {
	claudesdk.Effects
	lines []string
}

func (w *writes) Write(line claudesdk.Write) { w.lines = append(w.lines, string(line.Line)) }
