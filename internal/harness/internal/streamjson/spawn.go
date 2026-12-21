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
	"github.com/victorarias/attn/internal/launchenv"
)

const (
	credentialHeader   = "Bearer ${" + harness.AgentCredentialEnv + "}"
	systemPromptPreset = "claude_code"
	chatTitle          = "attn chat"
)

var disallowedTools = []string{"AskUserQuestion"}

var chatSettings = claudesdk.SettingsOption(`{"idleCompaction":false}`)

var inheritedEnvSDKAdds = []string{"NoDefaultCurrentDirectoryInExePath=1"}

func (m *mapper) Spawn(ctx context.Context, s chat.Spawning) (chat.Spawn, error) {
	head, err := m.c.Log().Head(ctx)
	if err != nil {
		return chat.Spawn{}, err
	}
	o, runs, instructed, err := m.options(ctx, s.Dir, head.AgentSession)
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
	return chat.Spawn{Argv: append([]string{l.Command}, l.Args...), Env: l.Env, Dir: l.Dir, Out: w.lines, State: state, Instructed: instructed}, nil
}

func (m *mapper) options(ctx context.Context, dir, session string) (claudesdk.Options, model, int, error) {
	def := m.h.def
	executable, err := m.h.host.Executable(def.ID(), harness.Chat, def.Executable, "")
	if err != nil {
		return claudesdk.Options{}, model{}, 0, err
	}
	tools, offered := m.h.host.ChatTools(m.c.ID())
	inAttn := launchenv.Agent{Name: string(def.ID()), Caller: string(harness.ChatAnchor(m.c.ID())), Attn: launchenv.ActiveAttnExecutable(), Routing: m.h.host.SpawnRoutingEnv()}
	if offered {
		inAttn.Own = []string{harness.AgentCredentialEnv + "=" + tools.Credential}
	}
	o := claudesdk.Options{
		PathToClaudeCodeExecutable: claudesdk.Value(executable),
		Env:                        append(claude.Identity(inAttn.Env(launchenv.MergeEnvironment(m.h.host.LoginEnv(), def.ExtraEnv(m.h.host.Setting)))), inheritedEnvSDKAdds...),
		CanUseTool:                 chatAnswersEveryCall,
		DisallowedTools:            claudesdk.Value(disallowedTools),
		IncludePartialMessages:     claudesdk.Value(true),
		Settings:                   claudesdk.Value(chatSettings),
	}
	if dir != "" {
		o.Cwd = claudesdk.Value(dir)
	}
	if !claude.SettingsNameAMode(o.Env, dir) {
		o.PermissionMode = claudesdk.Value(string(claudesdk.PermissionModeAuto))
	}
	prompt := claudesdk.SystemPrompt{Type: claudesdk.SystemPromptPreset, Preset: systemPromptPreset}
	if session := m.h.host.Sessions().Get(m.c.ID()); session != nil && session.Bot != nil {
		prompt.Snapshot = claudesdk.Value(false)
	}
	version := m.c.InstructionsVersion()
	instructed := 0
	if text := m.h.host.Sessions().Instructions(m.c.ID(), offered); text != "" {
		prompt.Append = claudesdk.Value(text)
		instructed = version
	}
	o.SystemPrompt = claudesdk.Value(prompt)
	if offered {
		server, err := json.Marshal(map[string]any{"type": "http", "url": tools.URL, "headers": map[string]string{"Authorization": credentialHeader}})
		if err != nil {
			return claudesdk.Options{}, model{}, 0, err
		}
		o.McpServers = claudesdk.Value(claudesdk.Record[claudesdk.McpServerConfig]{{Key: tools.Name, Value: claudesdk.McpServerConfig{JSON: server}}})
	}
	var runs model
	if picked, err := chat.ModelOf(ctx, m.c.Log()); err != nil {
		return claudesdk.Options{}, model{}, 0, err
	} else if picked != nil && picked.Harness == def.ID() {
		runs = setModel(&o, *picked)
	}
	if session != "" {
		o.Resume = claudesdk.Value(session)
	} else {
		o.Title = claudesdk.Value(chatTitle)
	}
	return o, runs, instructed, nil
}

func setModel(o *claudesdk.Options, picked chatlog.Model) model {
	if picked.ID != "" {
		o.Model = claudesdk.Value(picked.ID)
	}
	if picked.Effort != "" {
		o.Effort = claudesdk.Value(picked.Effort)
	}
	return model{ID: picked.ID, Effort: picked.Effort}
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
