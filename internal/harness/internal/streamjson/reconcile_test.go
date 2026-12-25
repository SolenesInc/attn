package streamjson

import (
	"context"
	"encoding/json"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

type spawnTestLife struct{ ctx context.Context }

func (l spawnTestLife) Context() context.Context { return l.ctx }
func (l spawnTestLife) Go(string, func()) bool   { return true }
func (l spawnTestLife) Do(string, func()) bool   { return true }
func (l spawnTestLife) Hold(string) (func(), bool) {
	return func() {}, true
}

type spawnTestSessions struct {
	harness.HostSessions
	dir          string
	version      int
	instructions string
}

func (s *spawnTestSessions) Get(id harness.SessionID) *protocol.Session {
	return &protocol.Session{ID: id, Directory: s.dir, Agent: string(chatdef.ClaudeCode.ID()), Kind: harness.Chat}
}
func (s *spawnTestSessions) RefuseStart(harness.SessionID) error { return nil }

func (s *spawnTestSessions) Instructions(harness.SessionID, bool, string, string) (string, int) {
	return s.instructions, s.version
}
func (s *spawnTestSessions) BotChatShows(harness.SessionID) string             { return "" }
func (s *spawnTestSessions) InstructionsVersion(harness.SessionID, string) int { return s.version }

type spawnTestHost struct {
	harness.Host
	life     spawnTestLife
	clock    *stepclock.Clock
	sessions *spawnTestSessions
	loginEnv []string
	plugins  []harness.MCPServer
}

func (h *spawnTestHost) Life() harness.Life             { return h.life }
func (h *spawnTestHost) Clock() harness.Clock           { return h.clock }
func (h *spawnTestHost) Sessions() harness.HostSessions { return h.sessions }
func (h *spawnTestHost) LoginEnv() []string             { return h.loginEnv }
func (h *spawnTestHost) SpawnRoutingEnv() []string      { return nil }
func (h *spawnTestHost) Logf(string, ...any)            {}
func (h *spawnTestHost) Executable(harness.ID, harness.Kind, harness.Executable, string) (string, error) {
	return "/usr/bin/true", nil
}
func (h *spawnTestHost) Setting(s *setting.Setting) string {
	if s == setting.ChatAgentsEnabled {
		return "true"
	}
	return ""
}
func (h *spawnTestHost) ChatTools(harness.SessionID, string) (harness.AgentTools, bool) {
	return harness.AgentTools{}, false
}
func (h *spawnTestHost) PluginMCPServers() []harness.MCPServer { return h.plugins }

func TestStreamJSONDeclarativeInstructionVersioningWithoutBotSpecialCase(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	dir := t.TempDir()
	log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	sess := &spawnTestSessions{dir: dir, version: 0, instructions: "Static instructions."}
	host := &spawnTestHost{
		life:     spawnTestLife{ctx: ctx},
		clock:    stepclock.New(),
		sessions: sess,
		loginEnv: []string{"ACME_SECRET=top-secret-value"},
		plugins: []harness.MCPServer{
			{Name: "acme", URL: "https://acme.example/mcp", Headers: map[string]string{"Authorization": "Bearer ${ACME_SECRET}"}},
		},
	}
	var current *mapper
	h := &Harness{def: chatdef.ClaudeCode, host: host}
	h.Harness = chat.New(chatdef.ClaudeCode, host, chat.Deps{
		Log: func() (*chatlog.Log, error) { return log, nil },
	}, func(c *chat.Chat) chat.Mapper {
		current = &mapper{h: h, c: c}
		return current
	})

	cl := log.Chat("s-nonbot")
	if _, held, err := cl.Hold(ctx, chatdef.ClaudeCode.ID()); err != nil || !held {
		t.Fatalf("Hold = (%v, %v), want held", held, err)
	}
	if _, err := h.Model(ctx, "s-nonbot", "", ""); err != nil {
		t.Fatal(err)
	}
	if current == nil {
		t.Fatal("expected mapper to be created")
	}

	parseInit := func(t *testing.T, out []string) (appendText string, snapshot *bool, mcpRaw json.RawMessage) {
		t.Helper()
		if len(out) == 0 {
			t.Fatal("Spawn produced no initialize frame")
		}
		var frame struct {
			Request struct {
				Subtype            string          `json:"subtype"`
				AppendSystemPrompt string          `json:"appendSystemPrompt"`
				Snapshot           *bool           `json:"systemPromptSnapshot"`
				McpServers         json.RawMessage `json:"mcpServers"`
			} `json:"request"`
		}
		if err := json.Unmarshal([]byte(out[0]), &frame); err != nil {
			t.Fatalf("parse initialize %s: %v", out[0], err)
		}
		if frame.Request.Subtype != "initialize" {
			t.Fatalf("first line subtype = %q, want initialize", frame.Request.Subtype)
		}
		return frame.Request.AppendSystemPrompt, frame.Request.Snapshot, frame.Request.McpServers
	}

	unversioned, err := current.Spawn(ctx, chat.Spawning{
		Dir:     dir,
		Agent:   "a1",
		Desired: chatlog.Desired{Harness: chatdef.ClaudeCode.ID(), InstructionsVersion: 0},
	})
	if err != nil {
		t.Fatal(err)
	}
	appendText, snapshot, mcpRaw := parseInit(t, unversioned.Out)
	if appendText != "Static instructions." || snapshot != nil {
		t.Fatalf("unversioned init = (append=%q, snapshot=%v), want static text and nil snapshot", appendText, snapshot)
	}
	if string(mcpRaw) == "" || !json.Valid(mcpRaw) {
		t.Fatalf("mcpServers = %s, want valid JSON", mcpRaw)
	}
	var mcpMap map[string]map[string]any
	if err := json.Unmarshal(mcpRaw, &mcpMap); err != nil {
		t.Fatal(err)
	}
	hdrs, _ := mcpMap["acme"]["headers"].(map[string]any)
	if hdrs["Authorization"] != "Bearer ${ACME_SECRET}" {
		t.Fatalf("streamjson mcpServers header = %v, want unexpanded env reference", hdrs["Authorization"])
	}

	sess.version = 101
	sess.instructions = "Non-bot versioned v1."
	versioned, err := current.Spawn(ctx, chat.Spawning{
		Dir:        dir,
		Agent:      "a2",
		Desired:    chatlog.Desired{Harness: chatdef.ClaudeCode.ID(), InstructionsVersion: 101},
		DesiredGen: 2,
	})
	if err != nil {
		t.Fatal(err)
	}
	appendText, snapshot, _ = parseInit(t, versioned.Out)
	if appendText != "Non-bot versioned v1." || snapshot == nil || *snapshot {
		t.Fatalf("versioned non-bot init = (append=%q, snapshot=%v), want v1 text and snapshot=false without Bot field", appendText, snapshot)
	}
	if versioned.Applied == nil || !versioned.Applied.Instructed || !versioned.Applied.InstructionsInSession || versioned.Applied.InstructionsVersion != 101 {
		t.Fatalf("versioned Applied = %+v, want Instructed=true InstructionsInSession=true Version=101", versioned.Applied)
	}

	fx := &effects{
		m:  current,
		st: &chat.Step{Desired: chatlog.Desired{Harness: chatdef.ClaudeCode.ID(), InstructionsVersion: 202}, Applied: *versioned.Applied},
	}
	plan, err := fx.reconcile(chat.Drift{Instructions: true}, false)
	if err != nil {
		t.Fatal(err)
	}
	if plan.Action != chat.RestartWhenIdle {
		t.Fatalf("idle instruction drift reconcile plan = %+v, want RestartWhenIdle", plan)
	}

	sess.version = 202
	sess.instructions = "Updated v2 instructions."
	staleDesiredSpawn, err := current.Spawn(ctx, chat.Spawning{
		Dir:        dir,
		Agent:      "a3",
		Desired:    chatlog.Desired{Harness: chatdef.ClaudeCode.ID(), InstructionsVersion: 0},
		DesiredGen: 3,
	})
	if err != nil {
		t.Fatal(err)
	}
	appendText, snapshot, _ = parseInit(t, staleDesiredSpawn.Out)
	if appendText != "Updated v2 instructions." || snapshot == nil || *snapshot {
		t.Fatalf("stale-Desired spawn init = (append=%q, snapshot=%v), want v2 text and snapshot=false", appendText, snapshot)
	}
	if staleDesiredSpawn.Applied == nil || staleDesiredSpawn.Applied.InstructionsVersion != 202 {
		t.Fatalf("stale-Desired spawn Applied = %+v, want InstructionsVersion=202", staleDesiredSpawn.Applied)
	}
}
