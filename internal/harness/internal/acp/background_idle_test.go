package acp

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

type bgTestLife struct {
	ctx context.Context
	wg  sync.WaitGroup
}

func (l *bgTestLife) Context() context.Context { return l.ctx }
func (l *bgTestLife) Go(_ string, fn func()) bool {
	if l.ctx.Err() != nil {
		return false
	}
	l.wg.Add(1)
	go func() {
		defer l.wg.Done()
		fn()
	}()
	return true
}
func (l *bgTestLife) Do(_ string, fn func()) bool {
	if l.ctx.Err() != nil {
		return false
	}
	fn()
	return true
}
func (l *bgTestLife) Hold(string) (func(), bool) { return func() {}, true }

type bgTestSessions struct {
	harness.HostSessions
	dir string
}

func (s bgTestSessions) Get(id harness.SessionID) *protocol.Session {
	return &protocol.Session{ID: id, Directory: s.dir, Agent: "test-acp", Kind: harness.Chat}
}
func (bgTestSessions) Instructions(harness.SessionID, bool) string { return "" }
func (bgTestSessions) InstructionsVersion(harness.SessionID) int   { return 0 }

type bgTestEvents struct{ harness.Events }

func (bgTestEvents) Turn(harness.Reporter, time.Time, harness.TurnEvent) {}
func (bgTestEvents) Prompt(harness.Reporter, time.Time, harness.Prompt)  {}
func (bgTestEvents) Replied(harness.SessionID)                           {}
func (bgTestEvents) Usage(harness.SessionID, string, bool, []sessioncost.Observation) {
}

type bgTestHost struct {
	harness.Host
	t        *testing.T
	clock    *stepclock.Clock
	life     *bgTestLife
	sessions bgTestSessions
	exe      string
}

func (h bgTestHost) Clock() harness.Clock           { return h.clock }
func (h bgTestHost) Life() harness.Life             { return h.life }
func (h bgTestHost) Sessions() harness.HostSessions { return h.sessions }
func (h bgTestHost) Events() harness.Events         { return bgTestEvents{} }
func (h bgTestHost) ChatTools(harness.SessionID) (harness.AgentTools, bool) {
	return harness.AgentTools{}, false
}
func (h bgTestHost) PluginMCPServers() []harness.MCPServer { return nil }
func (h bgTestHost) Logf(format string, args ...any)       { h.t.Logf(format, args...) }
func (h bgTestHost) LoginEnv() []string                    { return os.Environ() }
func (h bgTestHost) SpawnRoutingEnv() []string             { return nil }
func (h bgTestHost) DataDir() string                       { return h.sessions.dir }
func (h bgTestHost) Executable(harness.ID, harness.Kind, harness.Executable, string) (string, error) {
	return h.exe, nil
}
func (h bgTestHost) Setting(s *setting.Setting) string {
	if s == setting.ChatAgentsEnabled {
		return "true"
	}
	return ""
}

func TestACPBackgroundCallsClearIdleLatchOnCompletion(t *testing.T) {
	bin := os.Getenv("ATTN_TEST_PTY_HOST")
	if bin == "" {
		t.Fatal("ATTN_TEST_PTY_HOST is unset: run this test through scripts/test-go.sh")
	}
	dir, err := os.MkdirTemp("/tmp", "acp-bg")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	gate1 := filepath.Join(dir, "gate1")
	gate2 := filepath.Join(dir, "gate2")
	for _, g := range []string{gate1, gate2} {
		if err := syscall.Mkfifo(g, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	script := filepath.Join(dir, "fake-bg-acp.sh")
	body := fmt.Sprintf(`#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%%s,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%%s,"result":{"sessionId":"sess-bg"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      id=$(printf '%%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-bg","update":{"sessionUpdate":"tool_call","toolCallId":"bg-1","title":"task 1","kind":"execute","status":"in_progress","_meta":{"claudeCode":{"toolName":"Bash","toolResponse":{"backgroundTaskId":"task-1"}}}}}}\n'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-bg","update":{"sessionUpdate":"tool_call","toolCallId":"bg-2","title":"task 2","kind":"execute","status":"in_progress","_meta":{"claudeCode":{"toolName":"Bash","toolResponse":{"backgroundTaskId":"task-2"}}}}}}\n'
      printf '{"jsonrpc":"2.0","id":%%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      read -r _ < %q
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-bg","update":{"sessionUpdate":"tool_call_update","toolCallId":"bg-1","status":"completed"}}}\n'
      read -r _ < %q
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-bg","update":{"sessionUpdate":"tool_call_update","toolCallId":"bg-2","status":"failed"}}}\n'
      ;;
  esac
done
`, gate1, gate2)
	if err := os.WriteFile(script, []byte(body), 0o700); err != nil {
		t.Fatal(err)
	}

	log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	dataRoot := filepath.Join(dir, "data")
	hosts := harnesshost.New(harnesshost.Config{
		DataRoot:         dataRoot,
		DaemonInstanceID: "test-bg",
		Artifact:         ptyhost.Artifact{ID: "test", Path: bin},
	})
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	life := &bgTestLife{ctx: ctx}
	t.Cleanup(func() {
		cancel()
		life.wg.Wait()
		hosts.Close()
		for _, r := range harnesshost.ReapDataDir(dataRoot) {
			if r.Outcome != procreap.ReapTerminated && r.Outcome != procreap.ReapAlreadyGone {
				t.Errorf("harness host %s (pid %d) %s: %v", r.ID, r.PID, r.Outcome, r.Err)
			}
		}
	})

	clock := stepclock.New()
	def := chatdef.Definition{
		Protocol:        chatdef.ACP,
		Harness:         harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
		MarksBackground: true,
	}
	h := newHarness(def, nil, bgTestHost{
		t:        t,
		clock:    clock,
		life:     life,
		sessions: bgTestSessions{dir: dir},
		exe:      script,
	}, chat.Deps{
		Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
		Log:   func() (*chatlog.Log, error) { return log, nil },
	})

	cl := log.Chat("s-bg")
	if _, held, err := cl.Hold(ctx, "test-acp"); err != nil || !held {
		t.Fatalf("Hold = (%v, %v), want held", held, err)
	}
	if custody := h.Conversation(harness.SessionFacts{Session: "s-bg"}).Deliver(ctx, harness.Input{ID: "in-1", Voice: harness.VoiceUser, Text: "go"}); custody.Outcome != harness.Taken {
		t.Fatalf("Deliver = %+v, want Taken", custody)
	}

	awaitEntries := func(pred func([]chatlog.Entry) bool) []chatlog.Entry {
		t.Helper()
		var pos int64
		for {
			page, err := cl.Page(ctx, 0, 100)
			if err != nil {
				t.Fatal(err)
			}
			if pred(page.Entries) {
				return page.Entries
			}
			pos = page.Position
			if _, err := cl.Wait(ctx, pos); err != nil {
				t.Fatal(err)
			}
		}
	}

	awaitEntries(func(entries []chatlog.Entry) bool {
		for _, e := range entries {
			if _, ok := e.Data.(chatlog.End); ok {
				return true
			}
		}
		return false
	})
	if armings := clock.Armings(); armings != 0 {
		t.Fatalf("ChatIdleTimer armed while both background calls are still running (armings=%d)", armings)
	}

	if err := os.WriteFile(gate1, []byte("go\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	awaitEntries(func(entries []chatlog.Entry) bool {
		for _, e := range entries {
			if call, ok := e.Data.(chatlog.Call); ok && call.Task == "task-1" && call.Status == chatlog.CallDone {
				return true
			}
		}
		return false
	})
	if armings := clock.Armings(); armings != 0 {
		t.Fatalf("ChatIdleTimer armed while bg-2 is still running (armings=%d)", armings)
	}

	before := clock.Armings()
	if err := os.WriteFile(gate2, []byte("go\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if !clock.AwaitArmedSince(ctx, harness.ChatIdleTimer, before) {
		t.Fatal("ChatIdleTimer did not arm after all background calls finished")
	}

	entries := awaitEntries(func(entries []chatlog.Entry) bool {
		for _, e := range entries {
			if call, ok := e.Data.(chatlog.Call); ok && call.Task == "task-2" && call.Status == chatlog.CallFailed {
				return true
			}
		}
		return false
	})
	replayed := &handler{harness: h, agent: chat.Agent{ID: "a-replay"}, calls: map[string]chatlog.Call{}}
	for _, e := range entries {
		if call, ok := e.Data.(chatlog.Call); ok {
			e.ID = callID("a-replay", call.Task)
			replayed.observe(e)
		}
	}
	if replayed.hasActiveBackground() {
		t.Fatal("replayed handler latched active background after completed/failed background calls")
	}

	clock.Advance(15 * time.Minute)
	for {
		head, err := cl.Head(ctx)
		if err != nil {
			t.Fatal(err)
		}
		if head.JournalEnded != "" && head.JournalEnded == head.Journal.Host {
			break
		}
		if _, err := cl.Wait(ctx, head.Position); err != nil {
			t.Fatal(err)
		}
	}
}
