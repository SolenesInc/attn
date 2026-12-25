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

func (s stubSessions) List() []*protocol.Session { return s.list }
func (s stubSessions) Get(id harness.SessionID) *protocol.Session {
	for _, listed := range s.list {
		if string(listed.ID) == string(id) {
			return listed
		}
	}
	return nil
}
func (s stubSessions) Remote(harness.SessionID) bool                     { return false }
func (s stubSessions) BotChatShows(harness.SessionID) string             { return "" }
func (s stubSessions) InstructionsVersion(harness.SessionID, string) int { return 0 }
func (stubSessions) BotNotes(_ context.Context, _ harness.SessionID, told harness.BotTold) ([]string, harness.BotTold) {
	return nil, told
}
func (s stubSessions) BeginLaunch(harness.SessionID, string, string, string) {}
func (s stubSessions) RestoreRun(harness.SessionID, string)                  {}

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
	dir      string
}

func (h *stubHost) Clock() harness.Clock           { return h.clock }
func (h *stubHost) Life() harness.Life             { return h.life }
func (h *stubHost) Sessions() harness.HostSessions { return h.sessions }
func (h *stubHost) Events() harness.Events         { return h.events }
func (h *stubHost) DataDir() string                { return h.dir }
func (h *stubHost) ChatTools(harness.SessionID, string) (harness.AgentTools, bool) {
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

func (m *stubMapper) Steers(context.Context) (bool, error) { return false, nil }
func (m *stubMapper) Offered(string) (string, []string)    { return "", nil }
func (m *stubMapper) ResolveModel(_, id string) string     { return id }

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
	if _, err := c.conn(agent).step(ctx, nil, false); err != nil {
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

type recordingExitMapper struct {
	stubMapper
	mu    sync.Mutex
	exits []Exit
}

func (m *recordingExitMapper) Step(st *Step) error {
	m.steps.Add(1)
	for _, got := range st.Got {
		if got.Exited != nil {
			m.mu.Lock()
			m.exits = append(m.exits, *got.Exited)
			m.mu.Unlock()
		}
	}
	return nil
}

func TestConnRunSynthesizesHostGoneWhenHostDiesBeforeCreatingJournal(t *testing.T) {
	t.Run("zero-offset-missing-journal-synthesizes-host-gone", func(t *testing.T) {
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
		agent := Agent{Host: host, ID: "a-zero"}
		if err := os.MkdirAll(host.AgentDir(agent.ID), 0o700); err != nil {
			t.Fatal(err)
		}

		ctx := context.Background()
		cl := log.Chat("c-zero")
		if _, err := cl.Commit(ctx, chatlog.Batch{
			Journal: &chatlog.Mark{Host: agent.Journal(), Offset: 0},
		}); err != nil {
			t.Fatal(err)
		}

		mapper := &recordingExitMapper{}
		conn := Open(cl, agent, mapper)
		if err := conn.Run(ctx); !errors.Is(err, ErrEnded) {
			t.Fatalf("Conn.Run with dead host and missing journal = %v, want ErrEnded", err)
		}
		mapper.mu.Lock()
		exits := append([]Exit(nil), mapper.exits...)
		mapper.mu.Unlock()
		if len(exits) != 1 || !exits[0].HostGone {
			t.Fatalf("mapper exits = %+v, want one synthesized HostGone exit", exits)
		}
		head, err := cl.Head(ctx)
		if err != nil {
			t.Fatal(err)
		}
		if head.JournalEnded != agent.Journal() {
			t.Fatalf("head.JournalEnded = %q, want %q", head.JournalEnded, agent.Journal())
		}
		if _, err := os.Stat(host.AgentDir(agent.ID)); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("agent dir still exists after HostGone settlement: %v", err)
		}
	})

	t.Run("real-journal-exit-does-not-set-host-gone", func(t *testing.T) {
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
		agent := Agent{Host: host, ID: "a-real-exit"}
		if err := os.MkdirAll(host.AgentDir(agent.ID), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(harnesshost.JournalPath(host.AgentDir(agent.ID)), []byte("x 100 7\n"), 0o600); err != nil {
			t.Fatal(err)
		}

		ctx := context.Background()
		cl := log.Chat("c-real-exit")
		if _, err := cl.Commit(ctx, chatlog.Batch{
			Journal: &chatlog.Mark{Host: agent.Journal(), Offset: 0},
		}); err != nil {
			t.Fatal(err)
		}

		mapper := &recordingExitMapper{}
		conn := Open(cl, agent, mapper)
		if err := conn.Run(ctx); !errors.Is(err, ErrEnded) {
			t.Fatalf("Conn.Run with real journal exit = %v, want ErrEnded", err)
		}
		mapper.mu.Lock()
		exits := append([]Exit(nil), mapper.exits...)
		mapper.mu.Unlock()
		if len(exits) != 1 || exits[0].HostGone || exits[0].Code != 7 {
			t.Fatalf("mapper exits = %+v, want one real exit with Code=7 and HostGone=false", exits)
		}
	})
}

func TestChatRemoveSettlesStoredAndUnsettledRingsBeforeDeletingLog(t *testing.T) {
	dir := t.TempDir()
	log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	var mu sync.Mutex
	var deferred []func()
	events := &deferredSettledEvents{
		onSettled: func(item settledRing, done func()) {
			mu.Lock()
			deferred = append(deferred, done)
			mu.Unlock()
		},
	}
	host := &stubHost{
		clock:  stepclock.New(),
		life:   stubLife{ctx: ctx},
		events: &stubEvents{},
		dir:    dir,
	}
	hosts := harnesshost.New(harnesshost.Config{DataRoot: dir, DaemonInstanceID: "test"})
	def := chatdef.Definition{
		Protocol: chatdef.ACP,
		Harness:  harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
	}
	h := New(def, &deferredEventsHost{stubHost: host, events: events}, Deps{
		Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
		Log:   func() (*chatlog.Log, error) { return log, nil },
	}, func(*Chat) Mapper { return &stubMapper{} })

	cl := log.Chat("s-remove")
	if _, held, err := cl.Hold(ctx, "test-acp"); err != nil || !held {
		t.Fatalf("Hold = (%v, %v), want held", held, err)
	}
	ringOf := func(msg string) *protocol.InboxRingRecord {
		return &protocol.InboxRingRecord{Address: "session:s-remove", Stamp: "2026-12-21T00:00:00Z", Typed: []string{msg}}
	}
	if _, err := cl.Commit(ctx, chatlog.Batch{
		Inputs: []chatlog.InputChange{
			chatlog.Take{Input: chatlog.Input{ID: "in-stored", Author: chatlog.Author{ID: "attn", Name: "attn"}, Text: "m1", Turn: harness.Queue, Ring: ringOf("m1")}},
			chatlog.Take{Input: chatlog.Input{ID: "in-withdrawn", Author: chatlog.Author{ID: "attn", Name: "attn"}, Text: "m2", Turn: harness.Queue, Ring: ringOf("m2")}},
			chatlog.Move{ID: "in-withdrawn", To: chatlog.InputWithdrawn},
			chatlog.Take{Input: chatlog.Input{ID: "in-unsent", Author: chatlog.Author{ID: "attn", Name: "attn"}, Text: "m3", Turn: harness.Queue, Ring: ringOf("m3")}},
			chatlog.Move{ID: "in-unsent", To: chatlog.InputUnsent},
			chatlog.Take{Input: chatlog.Input{ID: "in-plain", Author: chatlog.Author{ID: "u", Name: "u"}, Text: "plain", Turn: harness.Queue}},
		},
	}); err != nil {
		t.Fatal(err)
	}

	c, err := h.chat("s-remove")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(c.Folder(), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(c.Folder(), "agent.db"), []byte("words"), 0o600); err != nil {
		t.Fatal(err)
	}
	c.remove(ctx)
	if _, err := os.Stat(c.Folder()); !errors.Is(err, os.ErrNotExist) {
		t.Errorf("a closed chat's files outlive it: %v", err)
	}

	got := map[string]bool{}
	events.mu.Lock()
	for _, s := range events.settled {
		if s.placed {
			t.Errorf("ring %s settled as placed=true on remove, want false", s.id)
		}
		if got[s.id] {
			t.Errorf("ring %s settled more than once", s.id)
		}
		got[s.id] = true
	}
	events.mu.Unlock()
	for _, want := range []string{"in-stored", "in-withdrawn", "in-unsent"} {
		if !got[want] {
			t.Errorf("ring %s was not settled before remove (settled=%v)", want, got)
		}
	}
	if len(got) != 3 {
		t.Errorf("settled %d rings (%v), want exactly 3", len(got), got)
	}

	mu.Lock()
	callbacks := append([]func(){}, deferred...)
	mu.Unlock()
	for _, cb := range callbacks {
		cb()
	}

	storedAfter, err := log.Chat("s-remove").Stored(ctx)
	if err != nil || len(storedAfter) != 0 {
		t.Fatalf("Stored after remove = (%+v, %v), want empty", storedAfter, err)
	}
	unsettledAfter, err := log.Chat("s-remove").UnsettledRings(ctx)
	if err != nil || len(unsettledAfter) != 0 {
		t.Fatalf("UnsettledRings after remove = (%+v, %v), want empty", unsettledAfter, err)
	}
}

type deferredSettledEvents struct {
	harness.Events
	mu        sync.Mutex
	settled   []settledRing
	onSettled func(settledRing, func())
}

func (e *deferredSettledEvents) Settled(id string, ring protocol.InboxRingRecord, placed bool, _ *protocol.PeerTurn, done func()) {
	item := settledRing{id: id, ring: ring, placed: placed}
	e.mu.Lock()
	e.settled = append(e.settled, item)
	e.mu.Unlock()
	if e.onSettled != nil {
		e.onSettled(item, done)
	} else if done != nil {
		done()
	}
}

type deferredEventsHost struct {
	*stubHost
	events harness.Events
}

func (h *deferredEventsHost) Events() harness.Events { return h.events }

func TestARunThatAFailedStartCutsKeepsTheBotChatShowsOfItsAgent(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	host := &stubHost{clock: stepclock.New(), life: stubLife{ctx: t.Context()}, events: &stubEvents{}}
	h := New(chatdef.Definition{
		Protocol: chatdef.ACP,
		Harness:  harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
	}, host, Deps{Log: func() (*chatlog.Log, error) { return log, nil }}, func(*Chat) Mapper { return &stubMapper{} })
	c, err := h.chat("s-1")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := c.log.Commit(t.Context(), chatlog.Batch{Applied: &chatlog.Applied{Agent: "a-1", Shows: "last"}, Entries: []chatlog.Change{
		chatlog.Add{ID: "u", Data: chatlog.User{Text: "go"}},
		chatlog.Add{ID: "a", Data: chatlog.Assistant{Text: "On it."}},
	}}); err != nil {
		t.Fatal(err)
	}

	c.startFailed(t.Context(), errors.New("no agent"))

	page, err := c.log.Page(t.Context(), 0, 10)
	if err != nil {
		t.Fatal(err)
	}
	if end, ok := page.Entries[len(page.Entries)-1].Data.(chatlog.End); !ok || end.Outcome != chatlog.CutShort || end.Shows != "last" {
		t.Fatalf("the run ends in %+v, want it cut short under last", page.Entries[len(page.Entries)-1].Data)
	}
}

func TestUnderSentTheWindowAndTheTurnReportCarryTheSentTextAndNotTheNewestOne(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	host := &stubHost{
		clock:    stepclock.New(),
		life:     stubLife{ctx: t.Context()},
		sessions: stubSessions{list: []*protocol.Session{{ID: "s-1", Agent: "test-acp", Kind: harness.Chat}}},
		events:   &stubEvents{},
	}
	h := New(chatdef.Definition{
		Protocol: chatdef.ACP,
		Harness:  harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
	}, host, Deps{Log: func() (*chatlog.Log, error) { return log, nil }}, func(*Chat) Mapper { return &stubMapper{} })
	c, err := h.chat("s-1")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := c.log.Commit(t.Context(), chatlog.Batch{Applied: &chatlog.Applied{Agent: "a-1", Shows: "sent"}, Entries: []chatlog.Change{
		chatlog.Add{ID: "u", Data: chatlog.User{Text: "pay the rent"}},
		chatlog.Add{ID: "a", Data: chatlog.Assistant{Text: "The rent is paid.", Sent: true}},
		chatlog.Add{ID: "b", Data: chatlog.Assistant{Text: "Filed the receipt."}},
		chatlog.Add{ID: "e", Data: chatlog.End{Outcome: chatlog.Answered, Shows: "sent"}},
	}}); err != nil {
		t.Fatal(err)
	}

	window, ok := h.Window(t.Context(), harness.ConversationRef{Session: "s-1"})
	if !ok || len(window.Messages) != 1 || window.Messages[0].Content != "The rent is paid." {
		t.Errorf("the window is %+v (read: %v), want the sent text alone", window.Messages, ok)
	}
	report, err := lastRun(t.Context(), c.log, true)
	if err != nil {
		t.Fatal(err)
	}
	if report.said != "The rent is paid." {
		t.Errorf("the turn report says %q, want the sent text", report.said)
	}
}
