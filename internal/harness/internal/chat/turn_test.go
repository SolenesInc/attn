package chat

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

type stubLife struct {
	ctx context.Context
}

func (l stubLife) Context() context.Context    { return l.ctx }
func (l stubLife) Go(_ string, fn func()) bool { go fn(); return true }
func (l stubLife) Do(_ string, fn func()) bool { fn(); return true }
func (l stubLife) Hold(string) (func(), bool)  { return func() {}, true }

type stubSessions struct {
	harness.HostSessions
	list []*protocol.Session
}

func (s stubSessions) List() []*protocol.Session                             { return s.list }
func (s stubSessions) Get(harness.SessionID) *protocol.Session               { return nil }
func (s stubSessions) Remote(harness.SessionID) bool                         { return false }
func (s stubSessions) InstructionsVersion(harness.SessionID) int             { return 0 }
func (s stubSessions) BeginLaunch(harness.SessionID, string, string, string) {}

type settledRing struct {
	id     string
	ring   protocol.InboxRingRecord
	placed bool
}

type stubEvents struct {
	harness.Events
	mu       sync.Mutex
	settled  []settledRing
	settledC chan settledRing
	turns    []harness.TurnEvent
	turnC    chan harness.TurnEvent
}

func (e *stubEvents) Settled(id string, ring protocol.InboxRingRecord, placed bool, _ *protocol.PeerTurn, done func()) {
	item := settledRing{id: id, ring: ring, placed: placed}
	e.mu.Lock()
	e.settled = append(e.settled, item)
	e.mu.Unlock()
	if done != nil {
		done()
	}
	if e.settledC != nil {
		e.settledC <- item
	}
}

func (e *stubEvents) Turn(_ harness.Reporter, _ time.Time, ev harness.TurnEvent) {
	e.mu.Lock()
	e.turns = append(e.turns, ev)
	e.mu.Unlock()
	if e.turnC != nil {
		select {
		case e.turnC <- ev:
		default:
		}
	}
}

type stubHost struct {
	harness.Host
	clock    *stepclock.Clock
	life     stubLife
	sessions stubSessions
	events   *stubEvents
}

func (h *stubHost) Clock() harness.Clock           { return h.clock }
func (h *stubHost) Life() harness.Life             { return h.life }
func (h *stubHost) Sessions() harness.HostSessions { return h.sessions }
func (h *stubHost) Events() harness.Events         { return h.events }
func (h *stubHost) ChatTools(harness.SessionID) (harness.AgentTools, bool) {
	return harness.AgentTools{}, false
}
func (h *stubHost) PluginMCPServers() []harness.MCPServer { return nil }
func (h *stubHost) Logf(string, ...any)                   {}
func (h *stubHost) Setting(s *setting.Setting) string {
	if s == setting.ChatAgentsEnabled {
		return "true"
	}
	return ""
}

type stubMapper struct {
	steps atomic.Int32
}

func (m *stubMapper) Spawn(_ context.Context, s Spawning) (Spawn, error) {
	return Spawn{Argv: []string{"/bin/sh", "-c", "sleep 60"}, Dir: s.Dir}, nil
}

func (m *stubMapper) Step(st *Step) error {
	m.steps.Add(1)
	st.Change(chatlog.Add{ID: "n/step", Data: chatlog.Notice{Event: chatlog.NoticeInfo, Text: "step", At: st.Now()}})
	st.Report(Activity{Working: false, Turned: true})
	return nil
}

func (m *stubMapper) Working(context.Context) (bool, error) { return false, nil }
func (m *stubMapper) Offered(string) (string, []string)     { return "", nil }
func (m *stubMapper) ResolveModel(_, id string) string      { return id }

func TestConnRunDoesNotReSynthesizeHostGoneAfterJournalEnded(t *testing.T) {
	dir := t.TempDir()
	log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	hosts := harnesshost.New(harnesshost.Config{DataRoot: dir, DaemonInstanceID: "test"})
	host, err := hosts.Find("dead-incarnation")
	if err != nil {
		t.Fatal(err)
	}
	agent := Agent{Host: host, ID: "a-1"}
	if err := os.MkdirAll(host.AgentDir(agent.ID), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(harnesshost.JournalPath(host.AgentDir(agent.ID)), nil, 0o600); err != nil {
		t.Fatal(err)
	}

	ctx := context.Background()
	cl := log.Chat("c-1")
	if _, err := cl.Commit(ctx, chatlog.Batch{
		Journal:      &chatlog.Mark{Host: agent.Journal(), Offset: 0},
		JournalEnded: agent.Journal(),
	}); err != nil {
		t.Fatal(err)
	}

	mapper := &stubMapper{}
	conn := Open(cl, agent, mapper)
	if err := conn.Run(ctx); !errors.Is(err, ErrEnded) {
		t.Fatalf("Conn.Run after JournalEnded = %v, want ErrEnded", err)
	}
	if got := mapper.steps.Load(); got != 0 {
		t.Fatalf("mapper.Step ran %d times after JournalEnded, want 0", got)
	}
	if _, err := os.Stat(host.AgentDir(agent.ID)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("agent dir still exists after Conn.Run cleaned ended journal: %v", err)
	}
}

func TestConnStepReportsPostCommitPosition(t *testing.T) {
	dir := t.TempDir()
	log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	events := &stubEvents{turnC: make(chan harness.TurnEvent, 4)}
	host := &stubHost{
		clock:  stepclock.New(),
		life:   stubLife{ctx: ctx},
		events: events,
	}
	hosts := harnesshost.New(harnesshost.Config{DataRoot: dir, DaemonInstanceID: "test"})
	hh, err := hosts.Find("inc-1")
	if err != nil {
		t.Fatal(err)
	}
	def := chatdef.Definition{Protocol: chatdef.ACP, Harness: harness.Harness{ID: "test-acp", DisplayName: "Test ACP"}}
	h := New(def, host, Deps{
		Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
		Log:   func() (*chatlog.Log, error) { return log, nil },
	}, func(*Chat) Mapper { return &stubMapper{} })
	c, err := h.chat("s-pos")
	if err != nil {
		t.Fatal(err)
	}
	headBefore, err := c.log.Head(ctx)
	if err != nil {
		t.Fatal(err)
	}
	agent := Agent{Host: hh, ID: "a-1"}
	if _, err := c.conn(agent).step(ctx, headBefore, nil, false); err != nil {
		t.Fatal(err)
	}
	headAfter, err := c.log.Head(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if headAfter.Position <= headBefore.Position {
		t.Fatalf("expected commit to advance position: before=%d after=%d", headBefore.Position, headAfter.Position)
	}
	select {
	case ev := <-events.turnC:
		if int64(ev.Seq) != headAfter.Position {
			t.Fatalf("reported Seq = %d, want post-commit head.Position = %d (pre-commit was %d)", ev.Seq, headAfter.Position, headBefore.Position)
		}
	default:
		t.Fatal("expected Conn.step to report TurnEvent")
	}
}

func TestRecoverDrainsUnsettledRingsOnce(t *testing.T) {
	dir := t.TempDir()
	log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	events := &stubEvents{settledC: make(chan settledRing, 4)}
	host := &stubHost{
		clock:    stepclock.New(),
		life:     stubLife{ctx: ctx},
		sessions: stubSessions{list: []*protocol.Session{{ID: "s-1", Agent: "test-acp", Kind: harness.Chat}}},
		events:   events,
	}
	hosts := harnesshost.New(harnesshost.Config{DataRoot: dir, DaemonInstanceID: "test"})
	def := chatdef.Definition{
		Protocol: chatdef.ACP,
		Harness:  harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
	}
	h := New(def, host, Deps{
		Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
		Log:   func() (*chatlog.Log, error) { return log, nil },
	}, func(*Chat) Mapper { return &stubMapper{} })

	ring := &protocol.InboxRingRecord{Address: "session:s-1", Stamp: "2026-12-21T00:00:00Z", Typed: []string{"m-1"}}
	cl := log.Chat("s-1")
	if _, held, err := cl.Hold(ctx, "test-acp"); err != nil || !held {
		t.Fatalf("Hold = (%v, %v), want held", held, err)
	}
	if _, err := cl.Commit(ctx, chatlog.Batch{
		Inputs: []chatlog.InputChange{
			chatlog.Take{Input: chatlog.Input{ID: "in-1", Author: chatlog.Author{ID: "attn", Name: "attn"}, Text: "mail", Turn: harness.Queue, Ring: ring}},
			chatlog.Move{ID: "in-1", To: chatlog.InputWithdrawn},
		},
	}); err != nil {
		t.Fatal(err)
	}

	h.Recover(ctx, harness.RecoverProcesses)
	select {
	case got := <-events.settledC:
		if got.id != "in-1" || got.placed {
			t.Fatalf("drained ring = %+v, want in-1 returned (placed=false)", got)
		}
	default:
		t.Fatal("Recover did not drain unsettled ring")
	}

	if rem, err := cl.UnsettledRings(ctx); err != nil || len(rem) != 0 {
		t.Fatalf("UnsettledRings after Recover = (%+v, %v), want empty", rem, err)
	}
	h.Recover(ctx, harness.RecoverProcesses)
	events.mu.Lock()
	count := len(events.settled)
	events.mu.Unlock()
	if count != 1 {
		t.Fatalf("ring settled %d times across two Recovers, want 1", count)
	}
}

func TestIdleTimerArmsOnlyWhenDefinitionMarksBackground(t *testing.T) {
	for _, tc := range []struct {
		name            string
		marksBackground bool
	}{
		{"marks-background-arms-idle-timer", true},
		{"no-background-marks-records-idle-without-reaping", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dir := t.TempDir()
			log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { log.Close() })

			ctx, cancel := context.WithCancel(context.Background())
			t.Cleanup(cancel)
			clock := stepclock.New()
			host := &stubHost{
				clock:  clock,
				life:   stubLife{ctx: ctx},
				events: &stubEvents{},
			}
			hosts := harnesshost.New(harnesshost.Config{DataRoot: dir, DaemonInstanceID: "test"})
			hh, err := hosts.Find("inc-idle")
			if err != nil {
				t.Fatal(err)
			}
			def := chatdef.Definition{
				Protocol:        chatdef.ACP,
				Harness:         harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
				MarksBackground: tc.marksBackground,
			}
			h := New(def, host, Deps{
				Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
				Log:   func() (*chatlog.Log, error) { return log, nil },
			}, func(*Chat) Mapper { return &stubMapper{} })
			c, err := h.chat("s-idle")
			if err != nil {
				t.Fatal(err)
			}
			agent := Agent{Host: hh, ID: "a-idle"}
			c.mu.Lock()
			c.agent = &agent
			c.mu.Unlock()

			before := clock.Armings()
			c.rest(agent, true)
			c.mu.Lock()
			idle := c.idle
			c.mu.Unlock()
			if !idle {
				t.Fatal("c.idle = false after c.rest(agent, true), want true regardless of MarksBackground")
			}
			if tc.marksBackground {
				if !clock.AwaitArmedSince(ctx, harness.ChatIdleTimer, before) {
					t.Fatal("ChatIdleTimer was not armed when MarksBackground=true")
				}
			} else if clock.Armings() != before {
				t.Fatalf("ChatIdleTimer armed when MarksBackground=false (armings %d -> %d)", before, clock.Armings())
			}
		})
	}
}
