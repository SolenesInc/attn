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
	"github.com/victorarias/attn/internal/pausepoint"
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
	dir  string
	list []*protocol.Session
}

func (s bgTestSessions) List() []*protocol.Session { return s.list }
func (s bgTestSessions) Get(id harness.SessionID) *protocol.Session {
	for _, sess := range s.list {
		if sess.ID == id {
			return sess
		}
	}
	return &protocol.Session{ID: id, Directory: s.dir, Agent: "test-acp", Kind: harness.Chat}
}
func (bgTestSessions) Remote(harness.SessionID) bool                         { return false }
func (bgTestSessions) BeginLaunch(harness.SessionID, string, string, string) {}
func (bgTestSessions) RestoreRun(harness.SessionID, string)                  {}
func (bgTestSessions) RefuseStart(harness.SessionID) error                   { return nil }

func (bgTestSessions) Instructions(harness.SessionID, bool, string, string) (string, int) {
	return "", 0
}
func (bgTestSessions) BotChatShows(harness.SessionID) string             { return "" }
func (bgTestSessions) InstructionsVersion(harness.SessionID, string) int { return 0 }
func (bgTestSessions) BotNotes(_ context.Context, _ harness.SessionID, told harness.BotTold) ([]string, harness.BotTold) {
	return nil, told
}

type bgTestEvents struct{ harness.Events }

func (bgTestEvents) Turn(harness.Reporter, time.Time, harness.TurnEvent) {}
func (bgTestEvents) Prompt(harness.Reporter, time.Time, harness.Prompt)  {}
func (bgTestEvents) Said(harness.SessionID, string)                      {}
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
func (h bgTestHost) ChatTools(harness.SessionID, string) (harness.AgentTools, bool) {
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
	var replayed chat.Tail
	var turn chat.Turn
	for _, e := range entries {
		if call, ok := e.Data.(chatlog.Call); ok {
			e.ID = chat.CallID("a-replay", call.Task)
			replayed.Observe(string(def.ID()), "a-replay", e, &turn, chat.TailOptions{OpenOnOutput: true})
		}
	}
	if replayed.HasActiveBackground("a-replay") {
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

type pauseOnceRoute struct {
	point   string
	mu      sync.Mutex
	hit     bool
	reached chan struct{}
	release chan struct{}
}

func (r *pauseOnceRoute) Hold(name string, _ error) {
	if name != r.point {
		return
	}
	r.mu.Lock()
	if r.hit {
		r.mu.Unlock()
		return
	}
	r.hit = true
	r.mu.Unlock()
	close(r.reached)
	<-r.release
}

func (r *pauseOnceRoute) Armed() []string { return []string{r.point} }

func TestACPZeroOffsetHostGoneDoesNotWedgeSubsequentTurn(t *testing.T) {
	bin := os.Getenv("ATTN_TEST_PTY_HOST")
	if bin == "" {
		t.Fatal("ATTN_TEST_PTY_HOST is unset: run this test through scripts/test-go.sh")
	}
	for _, tc := range []struct {
		name                 string
		pausePoint           string
		releaseBeforeDeliver bool
	}{
		{name: "after-cleanup", pausePoint: pausepoint.ChatAgentEndHandled, releaseBeforeDeliver: true},
		{name: "before-agent-cleanup", pausePoint: pausepoint.ChatBatchCommitted},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dir, err := os.MkdirTemp("/tmp", "acp-gone")
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { _ = os.RemoveAll(dir) })

			script := filepath.Join(dir, "fake-recover-acp.sh")
			body := `#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"sess-recovered"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-recovered","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"recovered after host gone"}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      ;;
  esac
done
`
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
				DaemonInstanceID: "test-gone",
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

			route := &pauseOnceRoute{
				point:   tc.pausePoint,
				reached: make(chan struct{}),
				release: make(chan struct{}),
			}
			restore, err := pausepoint.InProcess(route)
			if err != nil {
				t.Fatal(err)
			}
			var releaseOnce sync.Once
			release := func() { releaseOnce.Do(func() { close(route.release) }) }
			t.Cleanup(func() {
				release()
				restore()
			})

			const sessionID harness.SessionID = "s-gone"
			deadHost, err := hosts.Find("dead-incarnation")
			if err != nil {
				t.Fatal(err)
			}
			deadAgent := chat.Agent{Host: deadHost, ID: "a-dead"}
			if err := os.MkdirAll(deadHost.AgentDir(deadAgent.ID), 0o700); err != nil {
				t.Fatal(err)
			}

			cl := log.Chat(string(sessionID))
			if _, held, err := cl.Hold(ctx, "test-acp"); err != nil || !held {
				t.Fatalf("Hold = (%v, %v), want held", held, err)
			}
			if _, err := cl.Commit(ctx, chatlog.Batch{
				Journal: &chatlog.Mark{Host: deadAgent.Journal(), Offset: 0},
			}); err != nil {
				t.Fatal(err)
			}

			def := chatdef.Definition{
				Protocol: chatdef.ACP,
				Harness:  harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
			}
			h := newHarness(def, nil, bgTestHost{
				t:     t,
				clock: stepclock.New(),
				life:  life,
				sessions: bgTestSessions{
					dir:  dir,
					list: []*protocol.Session{{ID: sessionID, Directory: dir, Agent: "test-acp", Kind: harness.Chat}},
				},
				exe: script,
			}, chat.Deps{
				Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
				Log:   func() (*chatlog.Log, error) { return log, nil },
			})

			h.Recover(ctx, harness.RecoverProcesses)
			select {
			case <-route.reached:
			case <-ctx.Done():
				t.Fatalf("timed out waiting for %s: %v", route.point, ctx.Err())
			}
			if tc.releaseBeforeDeliver {
				release()
			}
			for {
				head, err := cl.Head(ctx)
				if err != nil {
					t.Fatal(err)
				}
				if head.JournalEnded == deadAgent.Journal() {
					break
				}
				if _, err := cl.Wait(ctx, head.Position); err != nil {
					t.Fatal(err)
				}
			}

			waiting, err := cl.Waiting(ctx)
			if err != nil {
				t.Fatal(err)
			}
			if len(waiting) != 0 {
				t.Fatalf("zero-offset HostGone committed stale waiting rows: %+v", waiting)
			}
			outbox, err := cl.Outbox(ctx)
			if err != nil {
				t.Fatal(err)
			}
			if len(outbox) != 0 {
				t.Fatalf("zero-offset HostGone committed stale outbox rows: %+v", outbox)
			}

			if custody := h.Conversation(harness.SessionFacts{Session: sessionID}).Deliver(ctx, harness.Input{
				ID:    "in-after-gone",
				Voice: harness.VoiceUser,
				Text:  "still alive?",
			}); custody.Outcome != harness.Taken {
				t.Fatalf("Deliver after zero-offset HostGone = %+v, want Taken", custody)
			}
			release()

			for {
				page, err := cl.Page(ctx, 0, 100)
				if err != nil {
					t.Fatal(err)
				}
				var answered, sawReply bool
				for _, e := range page.Entries {
					switch d := e.Data.(type) {
					case chatlog.Assistant:
						if d.Text == "recovered after host gone" {
							sawReply = true
						}
					case chatlog.End:
						if d.Outcome == chatlog.Answered {
							answered = true
						}
					}
				}
				if answered && sawReply {
					break
				}
				if _, err := cl.Wait(ctx, page.Position); err != nil {
					t.Fatal(err)
				}
			}
		})
	}
}

func TestACPBackgroundCallsSurviveRestartThroughLoad(t *testing.T) {
	bin := os.Getenv("ATTN_TEST_PTY_HOST")
	if bin == "" {
		t.Fatal("ATTN_TEST_PTY_HOST is unset: run this test through scripts/test-go.sh")
	}
	dir, err := os.MkdirTemp("/tmp", "acp-bg-restart")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	gateMid := filepath.Join(dir, "gate-mid")
	gateDone := filepath.Join(dir, "gate-done")
	for _, g := range []string{gateMid, gateDone} {
		if err := syscall.Mkfifo(g, 0o600); err != nil {
			t.Fatal(err)
		}
	}

	script := filepath.Join(dir, "fake-bg-restart-acp.sh")
	body := fmt.Sprintf(`#!/bin/sh
turn=0
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%%s,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%%s,"result":{"sessionId":"sess-bg-restart"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      turn=$((turn + 1))
      id=$(printf '%%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      if [ "$turn" -eq 1 ]; then
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-bg-restart","update":{"sessionUpdate":"tool_call","toolCallId":"bg-1","title":"task 1","kind":"execute","status":"in_progress","_meta":{"claudeCode":{"toolName":"Bash","toolResponse":{"backgroundTaskId":"task-1"}}}}}}\n'
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-bg-restart","update":{"sessionUpdate":"usage_update","used":4200,"size":200000}}}\n'
        printf '{"jsonrpc":"2.0","id":%%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      else
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-bg-restart","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"second turn done"}}}}\n'
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-bg-restart","update":{"sessionUpdate":"usage_update","used":6400,"size":200000}}}\n'
        printf '{"jsonrpc":"2.0","id":%%s,"result":{"stopReason":"end_turn"}}\n' "$id"
        read -r _ < %q
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-bg-restart","update":{"sessionUpdate":"tool_call_update","toolCallId":"bg-1","title":"task 1 running","status":"in_progress"}}}\n'
        read -r _ < %q
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-bg-restart","update":{"sessionUpdate":"tool_call_update","toolCallId":"bg-1","status":"completed"}}}\n'
      fi
      ;;
  esac
done
`, gateMid, gateDone)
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
		DaemonInstanceID: "test-bg-restart",
		Artifact:         ptyhost.Artifact{ID: "test", Path: bin},
	})
	t.Cleanup(func() {
		hosts.Close()
		for _, r := range harnesshost.ReapDataDir(dataRoot) {
			if r.Outcome != procreap.ReapTerminated && r.Outcome != procreap.ReapAlreadyGone {
				t.Errorf("harness host %s (pid %d) %s: %v", r.ID, r.PID, r.Outcome, r.Err)
			}
		}
	})

	const sessionID harness.SessionID = "s-bg-restart"
	def := chatdef.Definition{
		Protocol:        chatdef.ACP,
		Harness:         harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
		MarksBackground: true,
	}
	sessions := bgTestSessions{
		dir:  dir,
		list: []*protocol.Session{{ID: sessionID, Directory: dir, Agent: "test-acp", Kind: harness.Chat}},
	}
	deps := chat.Deps{
		Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
		Log:   func() (*chatlog.Log, error) { return log, nil },
	}

	ctx1, cancel1 := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	life1 := &bgTestLife{ctx: ctx1}
	clock1 := stepclock.New()
	h1 := newHarness(def, nil, bgTestHost{
		t: t, clock: clock1, life: life1, sessions: sessions, exe: script,
	}, deps)

	cl := log.Chat(string(sessionID))
	if _, held, err := cl.Hold(ctx1, "test-acp"); err != nil || !held {
		t.Fatalf("Hold = (%v, %v), want held", held, err)
	}
	if custody := h1.Conversation(harness.SessionFacts{Session: sessionID}).Deliver(ctx1, harness.Input{
		ID: "in-1", Voice: harness.VoiceUser, Text: "go",
	}); custody.Outcome != harness.Taken {
		t.Fatalf("Deliver = %+v, want Taken", custody)
	}

	awaitEntries := func(ctx context.Context, pred func([]chatlog.Entry) bool) []chatlog.Entry {
		t.Helper()
		for {
			page, err := cl.Page(ctx, 0, 100)
			if err != nil {
				t.Fatal(err)
			}
			if pred(page.Entries) {
				return page.Entries
			}
			if _, err := cl.Wait(ctx, page.Position); err != nil {
				t.Fatal(err)
			}
		}
	}

	awaitEntries(ctx1, func(entries []chatlog.Entry) bool {
		for _, e := range entries {
			if _, ok := e.Data.(chatlog.End); ok {
				return true
			}
		}
		return false
	})
	if armings := clock1.Armings(); armings != 0 {
		t.Fatalf("ChatIdleTimer armed after turn 1 while background call is running (armings=%d)", armings)
	}

	if custody := h1.Conversation(harness.SessionFacts{Session: sessionID}).Deliver(ctx1, harness.Input{
		ID: "in-2", Voice: harness.VoiceUser, Text: "second turn while bg runs",
	}); custody.Outcome != harness.Taken {
		t.Fatalf("Deliver turn 2 = %+v, want Taken", custody)
	}
	awaitEntries(ctx1, func(entries []chatlog.Entry) bool {
		ends := 0
		for _, e := range entries {
			if _, ok := e.Data.(chatlog.End); ok {
				ends++
			}
		}
		return ends >= 2
	})
	if armings := clock1.Armings(); armings != 0 {
		t.Fatalf("ChatIdleTimer armed after turn 2 while turn 1 background call is running (armings=%d)", armings)
	}

	cancel1()
	life1.wg.Wait()

	ctx2, cancel2 := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	life2 := &bgTestLife{ctx: ctx2}
	t.Cleanup(func() {
		cancel2()
		life2.wg.Wait()
	})
	clock2 := stepclock.New()
	h2 := newHarness(def, nil, bgTestHost{
		t: t, clock: clock2, life: life2, sessions: sessions, exe: script,
	}, deps)
	h2.Recover(ctx2, harness.RecoverProcesses)

	if err := os.WriteFile(gateMid, []byte("mid\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	awaitEntries(ctx2, func(entries []chatlog.Entry) bool {
		for _, e := range entries {
			if call, ok := e.Data.(chatlog.Call); ok && call.Task == "task-1" && call.Title == "task 1 running" {
				return true
			}
		}
		return false
	})
	if armings := clock2.Armings(); armings != 0 {
		t.Fatalf("ChatIdleTimer armed after restart while background call from an earlier turn is still running (armings=%d)", armings)
	}

	before := clock2.Armings()
	if err := os.WriteFile(gateDone, []byte("done\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if !clock2.AwaitArmedSince(ctx2, harness.ChatIdleTimer, before) {
		t.Fatal("ChatIdleTimer did not arm after background call completed following restart")
	}

	clock2.Advance(15 * time.Minute)
	for {
		head, err := cl.Head(ctx2)
		if err != nil {
			t.Fatal(err)
		}
		if head.JournalEnded != "" && head.JournalEnded == head.Journal.Host {
			break
		}
		if _, err := cl.Wait(ctx2, head.Position); err != nil {
			t.Fatal(err)
		}
	}
}
