package attnx

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

const (
	keyEnv        = "OPENAI_API_KEY"
	mcpServersEnv = "ATTNX_MCP_SERVERS"
)

var errNoKey = fmt.Errorf("it needs an API key of OpenAI: set %s", setting.AttnxOpenAIKey.Key)

func (m *mapper) Spawn(ctx context.Context, s chat.Spawning) (chat.Spawn, error) {
	head, err := m.c.Log().Head(ctx)
	if err != nil {
		return chat.Spawn{}, err
	}
	raw, err := m.c.Log().State(ctx)
	if err != nil {
		return chat.Spawn{}, err
	}
	state, err := decodeSaved(raw)
	if err != nil {
		return chat.Spawn{}, err
	}
	if head.AgentSession == "" {
		state = saved{Session: s.Agent}
	}
	state.Session, state.Dir = cmp.Or(head.AgentSession, state.Session), s.Dir
	state.Opened, state.Refused = false, false
	executable, err := m.h.executable()
	if err != nil {
		return chat.Spawn{}, err
	}
	tools := m.c.Tools()
	env, err := m.env(ctx, tools)
	if err != nil {
		return chat.Spawn{}, err
	}
	if err := os.MkdirAll(m.c.Folder(), 0o700); err != nil {
		return chat.Spawn{}, err
	}
	applied := chatlog.Applied{Agent: s.Agent, Harness: m.h.def.ID(), ToolsHash: s.Desired.ToolsHash, DesiredGen: s.DesiredGen, Instructed: true, InstructionsInSession: true}
	setup, err := m.setup(s.Desired, tools, s.Dir, &applied)
	if err != nil {
		return chat.Spawn{}, err
	}
	out := []string{string(encode(open{Protocol: protocolVersion, After: configOf(head.AgentConfig).After, Setup: setup}))}
	for _, again := range state.Sending {
		line, err := m.submission(again)
		if err != nil {
			return chat.Spawn{}, err
		}
		out = append(out, string(line))
	}
	if state.Stopping {
		out = append(out, string(encode(stop{})))
	}
	encoded, err := state.encode()
	if err != nil {
		return chat.Spawn{}, err
	}
	argv := []string{executable, "serve", "--stdio", "--session", filepath.Join(m.c.Folder(), state.Session+".db")}
	return chat.Spawn{Argv: argv, Env: env, Dir: s.Dir, Out: out, State: encoded, Applied: &applied}, nil
}

func (m *mapper) env(ctx context.Context, tools chat.Tools) ([]string, error) {
	key, err := m.h.host.Secret(ctx, setting.AttnxOpenAIKey)
	if err != nil {
		return nil, err
	}
	if key == "" {
		return nil, errNoKey
	}
	own := []string{keyEnv + "=" + key}
	servers, err := mcpServers(tools)
	if err != nil {
		return nil, err
	}
	if servers != "" {
		own = append(own, mcpServersEnv+"="+servers)
	}
	inAttn := launchenv.Agent{Name: string(m.h.def.ID()), Caller: string(harness.ChatAnchor(m.c.ID())), Attn: launchenv.ActiveAttnExecutable(), Routing: m.h.host.SpawnRoutingEnv(), Own: own}
	return inAttn.Env(launchenv.Without(m.h.host.LoginEnv(), mcpServersEnv)), nil
}

type mcpServer struct {
	URL     string            `json:"url,omitempty"`
	Headers map[string]string `json:"headers,omitempty"`
	Command string            `json:"command,omitempty"`
	Args    []string          `json:"args,omitempty"`
	Env     map[string]string `json:"env,omitempty"`
}

func mcpServers(tools chat.Tools) (string, error) {
	servers := map[string]mcpServer{}
	for _, srv := range tools.Plugins {
		servers[srv.Name] = mcpServer{URL: srv.URL, Headers: maps.Clone(srv.ExpandedHeaders), Command: srv.Command, Args: srv.Args, Env: maps.Clone(srv.ExpandedEnv)}
	}
	if attn := tools.Attn; attn != nil {
		servers[attn.Name] = mcpServer{URL: attn.URL, Headers: map[string]string{"Authorization": "Bearer " + attn.Credential}}
	}
	if len(servers) == 0 {
		return "", nil
	}
	raw, err := json.Marshal(servers)
	return string(raw), err
}

func (m *mapper) setup(d chatlog.Desired, tools chat.Tools, dir string, applied *chatlog.Applied) (setup, error) {
	text, version := m.h.host.Sessions().Instructions(m.c.ID(), tools.HasAttn(), tools.LaunchMap)
	s := setup{Cwd: dir, Instructions: text}
	applied.InstructionsVersion, applied.Model, applied.Effort = version, "", ""
	applied.AgentMode = m.h.def.Modes[m.h.def.PermissionMode(d.PermissionMode)]
	s.FreeTools = []string{everyTool}
	if applied.AgentMode != everyTool {
		s.FreeTools = slices.Concat(fileTools, []string{codemode, stopTool}, m.h.def.ApprovedTools())
	}
	if d.Harness == m.h.def.ID() && d.Model != "" {
		ref, ok := refOf(d.Model)
		if !ok {
			return setup{}, errors.New("a model of attnx is named provider/model, not " + d.Model)
		}
		s.Model, s.Effort = &ref, d.Effort
		applied.Model, applied.Effort = d.Model, d.Effort
	}
	return s, nil
}

func (m *mapper) submission(s sending) ([]byte, error) {
	if s.Compacts {
		return encode(compact{Request: s.Request}), nil
	}
	content, err := m.pictures(s.Pictures)
	if err != nil {
		return nil, err
	}
	if s.Text != "" || len(content) == 0 {
		content = append([]part{{Type: "text", Text: s.Text}}, content...)
	}
	return encode(submit{Request: s.Request, Content: content, Mode: s.Mode}), nil
}

func (m *mapper) pictures(pictures []protocol.ChatPicture) ([]part, error) {
	var parts []part
	for _, picture := range pictures {
		data, err := m.c.Log().ReadPicture(picture.ID)
		if err != nil {
			return nil, err
		}
		parts = append(parts, part{Type: "image", Data: data, MimeType: picture.MediaType})
	}
	return parts, nil
}
