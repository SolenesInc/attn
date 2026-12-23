package sessionmonitor

import (
	"context"
	"errors"
	"sync"
	"testing"
	"time"

	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

type holdRecord struct {
	session  protocol.SessionID
	epoch    string
	revision uint64
}

type fakeSaver struct {
	mu           sync.Mutex
	holds        []holdRecord
	releases     []holdRecord
	saveErr      error
	moveErr      error
	onRelease    func(holdRecord)
	onAnnounce   func(holdRecord)
	saveCalls    int
	releaseCalls int
}

func (s *fakeSaver) SaveRuntime(session protocol.SessionID, _, view View, _ *CostSave) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.saveCalls++
	if s.saveErr != nil {
		return s.saveErr
	}
	s.holds = append(s.holds, holdRecord{session: session, epoch: view.Epoch.V, revision: view.Revision.V})
	return nil
}

func (s *fakeSaver) ReleaseSave(session protocol.SessionID, epoch string, revision uint64) func() {
	rec := holdRecord{session: session, epoch: epoch, revision: revision}
	s.mu.Lock()
	s.releaseCalls++
	s.releases = append(s.releases, rec)
	releasedAny := false
	kept := s.holds[:0]
	for _, h := range s.holds {
		if h.session == session && (epoch == "" || (h.epoch == epoch && h.revision <= revision)) {
			releasedAny = true
			continue
		}
		kept = append(kept, h)
	}
	s.holds = kept
	cb := s.onRelease
	announceCb := s.onAnnounce
	s.mu.Unlock()
	if cb != nil {
		cb(rec)
	}
	if !releasedAny || announceCb == nil {
		return nil
	}
	return func() { announceCb(rec) }
}

func (s *fakeSaver) MovePending(_, _ protocol.SessionID, _, _ []SavedConversation) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.moveErr
}

func (s *fakeSaver) openHolds(session protocol.SessionID) []holdRecord {
	s.mu.Lock()
	defer s.mu.Unlock()
	var out []holdRecord
	for _, h := range s.holds {
		if h.session == session {
			out = append(out, h)
		}
	}
	return out
}

func (s *fakeSaver) releaseCount() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.releaseCalls
}

type fakeHome struct {
	applyFn func(View) (bool, func())
}

func (h *fakeHome) ApplyView(view View) (bool, func()) {
	if h.applyFn != nil {
		return h.applyFn(view)
	}
	return true, nil
}

func (h *fakeHome) ResolveConversation(View) ConversationOutcome { return ConversationOutcome{} }

type fakeHost struct {
	mu      sync.Mutex
	clock   *stepclock.Clock
	goAllow bool
	goFn    func(string, func()) bool
	ended   bool
	homeFn  func(*Monitor) Home
	logFn   func(string, ...any)
	viewOwn map[harness.TerminalID]string
	doneCh  chan struct{}
}

func newFakeHost() *fakeHost {
	return &fakeHost{
		clock:   stepclock.New(),
		goAllow: true,
		viewOwn: make(map[harness.TerminalID]string),
		doneCh:  make(chan struct{}),
	}
}

func (h *fakeHost) Go(name string, fn func()) bool {
	h.mu.Lock()
	allow := h.goAllow && !h.ended
	custom := h.goFn
	h.mu.Unlock()
	if !allow {
		return false
	}
	if custom != nil {
		return custom(name, fn)
	}
	go fn()
	return true
}

func (h *fakeHost) Do(_ string, fn func()) bool {
	h.mu.Lock()
	allow := !h.ended
	h.mu.Unlock()
	if !allow {
		return false
	}
	fn()
	return true
}

func (h *fakeHost) AfterFunc(name string, delay time.Duration, fn func()) stepclock.Timer {
	return h.clock.AfterFunc(stepclock.Name(name), delay, fn)
}

func (h *fakeHost) Clock() *stepclock.Clock  { return h.clock }
func (h *fakeHost) Context() context.Context { return context.Background() }
func (h *fakeHost) Done() <-chan struct{}    { return h.doneCh }
func (h *fakeHost) Ended() bool              { h.mu.Lock(); defer h.mu.Unlock(); return h.ended }
func (h *fakeHost) Logf(format string, args ...any) {
	h.mu.Lock()
	fn := h.logFn
	h.mu.Unlock()
	if fn != nil {
		fn(format, args...)
	}
}
func (h *fakeHost) Debug() bool { return false }
func (h *fakeHost) HomeFor(m *Monitor) Home {
	if h.homeFn != nil {
		return h.homeFn(m)
	}
	return &fakeHome{}
}
func (h *fakeHost) Classify(context.Context, ClassifyRequest) (string, error)       { return "", nil }
func (h *fakeHost) ReadBranch(context.Context, string) (*attngit.BranchInfo, error) { return nil, nil }
func (h *fakeHost) ReadScreen(context.Context, harness.TerminalID) (string, error)  { return "", nil }
func (h *fakeHost) LiveTerminals(context.Context) map[harness.TerminalID]struct{}   { return nil }
func (h *fakeHost) ViewOwner(t harness.TerminalID) string {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.viewOwn[t]
}
func (h *fakeHost) Input(context.Context, harness.TerminalID, []byte) error { return nil }
func (h *fakeHost) PlaceInput(context.Context, harness.TerminalID, []byte, time.Duration) error {
	return nil
}
func (h *fakeHost) Conversation(harness.SessionFacts) harness.Conversation { return nil }
func (h *fakeHost) LocateTranscript(harness.ConversationRef) string        { return "" }
func (h *fakeHost) Adapter(harness.SessionID, harness.ID) harness.Adapter  { return nil }
func (h *fakeHost) NoteKey(harness.TerminalID, time.Time)                  {}
func (h *fakeHost) LastKey(harness.TerminalID) time.Time                   { return time.Time{} }
func (h *fakeHost) EnqueueTitle(*Monitor, string, string) error            { return nil }
func (h *fakeHost) ConversationApplied(*Monitor, ConversationOutcome)      {}
func (h *fakeHost) RunEnded(*Monitor, Run)                                 {}

func newTestBoundMonitor(host *fakeHost, saver *fakeSaver, session protocol.SessionID, terminal harness.TerminalID) (*Registry, *Monitor) {
	r := NewRegistry(host, saver)
	m := r.Start(nil, Start{
		Session:  session,
		Terminal: terminal,
		Launch: func() Launch {
			return Launch{Known: true, Agent: protocol.SessionAgent("claude"), State: protocol.SessionStateIdle}
		},
	})
	host.mu.Lock()
	host.viewOwn[terminal] = string(session)
	host.mu.Unlock()
	m.SetTerminals(string(session), []harness.TerminalID{terminal})
	return r, m
}

func TestPublishReleasesSaveWhenPendingHeadMoved(t *testing.T) {
	host := newFakeHost()
	saver := &fakeSaver{}
	_, m := newTestBoundMonitor(host, saver, "s-head", "term-1")

	convA := Conversation{ConversationObservation: ConversationObservation{NativeID: "conv-a"}, Terminal: "term-1"}
	m.mu.Lock()
	m.pendingConversations = []pendingConversation{{Conversation: convA, terminal: "term-1"}}
	m.pendingDirty = false
	m.pendingSession = "s-head"
	view := m.viewLocked()
	m.pendingConversations = nil
	m.mu.Unlock()

	applied, queued := m.publishOrQueue(view)
	if !applied || queued != headMoved {
		t.Fatalf("publishOrQueue = (%v, %v), want (true, headMoved)", applied, queued)
	}
	if open := saver.openHolds("s-head"); len(open) != 0 {
		t.Fatalf("open holds after headMoved = %+v, want none", open)
	}
	if saver.releaseCount() == 0 {
		t.Fatal("expected ReleaseSave to be called on headMoved")
	}
}

func TestApplyConversationReleasesSaveOnFailedApplyAndConcurrentSave(t *testing.T) {
	host := newFakeHost()
	spawned := make(chan func(), 1)
	released := make(chan holdRecord, 4)

	host.goFn = func(name string, fn func()) bool {
		if name == "applyMonitorConversation" {
			spawned <- fn
			return true
		}
		go fn()
		return true
	}
	saver := &fakeSaver{
		onRelease: func(rec holdRecord) {
			released <- rec
		},
	}
	host.homeFn = func(*Monitor) Home {
		return &fakeHome{
			applyFn: func(View) (bool, func()) {
				return false, nil
			},
		}
	}

	_, m := newTestBoundMonitor(host, saver, "s-apply", "term-1")
	convA := Conversation{ConversationObservation: ConversationObservation{NativeID: "conv-a"}, Terminal: "term-1"}
	m.mu.Lock()
	m.pendingConversations = []pendingConversation{{Conversation: convA, terminal: "term-1"}}
	m.pendingDirty = false
	m.pendingSession = "s-apply"
	view1 := m.viewLocked()
	m.mu.Unlock()

	applied, queued := m.publishOrQueue(view1)
	if !applied || queued == nil || queued == headMoved {
		t.Fatalf("publishOrQueue(view1) = (%v, %v), want queued conversationApply", applied, queued)
	}
	applyFn := <-spawned

	m.mu.Lock()
	view2 := m.viewLocked()
	m.mu.Unlock()
	applied2, queued2 := m.publishOrQueue(view2)
	if !applied2 || queued2 != queued {
		t.Fatalf("publishOrQueue(view2) = (%v, %v), want queued behind active apply", applied2, queued2)
	}
	if saver.releaseCount() != 0 {
		t.Fatalf("ReleaseSave called %d times while applyConversation still active, want 0", saver.releaseCount())
	}

	go applyFn()
	<-queued.done
	rec := <-released
	if rec.session != "s-apply" || rec.revision < view2.Revision.V {
		t.Fatalf("ReleaseSave = %+v, want session=s-apply revision>=%d", rec, view2.Revision.V)
	}
	if open := saver.openHolds("s-apply"); len(open) != 0 {
		t.Fatalf("open holds after failed applyConversation = %+v, want none", open)
	}
}

func TestProposeAndSettleReleaseSaveWhenPublishFails(t *testing.T) {
	t.Run("ProposeConversation_savePending_fails", func(t *testing.T) {
		host := newFakeHost()
		saver := &fakeSaver{moveErr: errors.New("disk full")}
		_, m := newTestBoundMonitor(host, saver, "s-prop-pending", "term-1")

		_, ok := m.ProposeConversation(ConversationObservation{NativeID: "conv-1"}, ConversationObserved, "term-1", "")
		if ok {
			t.Fatal("ProposeConversation succeeded despite MovePending error")
		}
		if open := saver.openHolds("s-prop-pending"); len(open) != 0 {
			t.Fatalf("open holds after ProposeConversation savePending error = %+v, want none", open)
		}
		if saver.releaseCount() == 0 {
			t.Fatal("expected ReleaseSave after ProposeConversation savePending error")
		}
	})

	t.Run("ProposeConversation_publish_fails", func(t *testing.T) {
		host := newFakeHost()
		host.goAllow = false
		saver := &fakeSaver{}
		_, m := newTestBoundMonitor(host, saver, "s-prop-pub", "term-1")

		_, ok := m.ProposeConversation(ConversationObservation{NativeID: "conv-1"}, ConversationObserved, "term-1", "")
		if ok {
			t.Fatal("ProposeConversation succeeded despite host.Go refusal")
		}
		if open := saver.openHolds("s-prop-pub"); len(open) != 0 {
			t.Fatalf("open holds after ProposeConversation publish failure = %+v, want none", open)
		}
		if saver.releaseCount() == 0 {
			t.Fatal("expected ReleaseSave after ProposeConversation publish failure")
		}
	})

	t.Run("SettleConversation_publish_fails", func(t *testing.T) {
		host := newFakeHost()
		saver := &fakeSaver{}
		r, m := newTestBoundMonitor(host, saver, "s-from", "term-1")
		bound := r.Start(nil, Start{
			Session:  "s-to",
			Terminal: "term-2",
			Launch: func() Launch {
				return Launch{Known: true, Agent: protocol.SessionAgent("claude"), State: protocol.SessionStateIdle}
			},
		})
		conv1 := Conversation{ConversationObservation: ConversationObservation{NativeID: "conv-1"}, Terminal: "term-1"}
		conv2 := Conversation{ConversationObservation: ConversationObservation{NativeID: "conv-2"}, Terminal: "term-1"}
		m.mu.Lock()
		m.pendingConversations = []pendingConversation{
			{Conversation: conv1, candidate: bound, terminal: "term-1"},
			{Conversation: conv2, terminal: "term-1"},
		}
		m.pendingSession = "s-from"
		m.mu.Unlock()

		host.mu.Lock()
		host.goAllow = false
		host.mu.Unlock()

		if !m.SettleConversation("conv-1", bound, "") {
			t.Fatal("SettleConversation returned false")
		}
		if open := saver.openHolds("s-to"); len(open) != 0 {
			t.Fatalf("open holds on bound after SettleConversation publish failure = %+v, want none", open)
		}
		if saver.releaseCount() == 0 {
			t.Fatal("expected ReleaseSave on bound after SettleConversation publish failure")
		}
	})
}

func TestReleaseSaveDetachesUnderCommitGateAndAnnouncesAfterUnlock(t *testing.T) {
	host := newFakeHost()
	var m *Monitor
	releaseHeldCommitGate := false
	announceUnlockedCommitGate := false

	saver := &fakeSaver{
		onRelease: func(holdRecord) {
			select {
			case m.commitGate <- struct{}{}:
				<-m.commitGate
				releaseHeldCommitGate = false
			default:
				releaseHeldCommitGate = true
			}
		},
		onAnnounce: func(holdRecord) {
			select {
			case m.commitGate <- struct{}{}:
				<-m.commitGate
				announceUnlockedCommitGate = true
			default:
				announceUnlockedCommitGate = false
			}
		},
	}
	_, m = newTestBoundMonitor(host, saver, "s-gate", "term-1")

	convA := Conversation{ConversationObservation: ConversationObservation{NativeID: "conv-a"}, Terminal: "term-1"}
	m.mu.Lock()
	m.pendingConversations = []pendingConversation{{Conversation: convA, terminal: "term-1"}}
	m.pendingDirty = false
	m.pendingSession = "s-gate"
	view := m.viewLocked()
	m.pendingConversations = nil
	m.mu.Unlock()

	applied, queued := m.publishOrQueue(view)
	if !applied || queued != headMoved {
		t.Fatalf("publishOrQueue = (%v, %v), want (true, headMoved)", applied, queued)
	}
	if !releaseHeldCommitGate {
		t.Fatal("ReleaseSave ran without holding commitGate")
	}
	if !announceUnlockedCommitGate {
		t.Fatal("announce callback ran while commitGate was still held")
	}
}

func TestReleaseSaveIfIdleAndStopProtectConcurrentApplyAndOtherEpochs(t *testing.T) {
	host := newFakeHost()
	applyEntered := make(chan struct{})
	applyUnblock := make(chan struct{})
	saver := &fakeSaver{}
	host.homeFn = func(*Monitor) Home {
		return &fakeHome{
			applyFn: func(view View) (bool, func()) {
				close(applyEntered)
				<-applyUnblock
				return true, nil
			},
		}
	}

	_, m := newTestBoundMonitor(host, saver, "s-iso", "term-1")
	m.mu.Lock()
	v1 := m.viewLocked()
	v2 := m.viewLocked()
	m.mu.Unlock()

	donePublish := make(chan bool, 1)
	go func() {
		donePublish <- m.publish(v2)
	}()
	<-applyEntered

	doneIdle := make(chan struct{})
	go func() {
		m.releaseSaveIfIdle(v1)
		close(doneIdle)
	}()

	if open := saver.openHolds("s-iso"); len(open) != 1 || open[0].revision != v2.Revision.V {
		t.Fatalf("open holds during active ApplyView(v2) = %+v, want hold for rev %d intact", open, v2.Revision.V)
	}
	close(applyUnblock)
	if !<-donePublish {
		t.Fatal("publish(v2) returned false")
	}
	<-doneIdle
	if open := saver.openHolds("s-iso"); len(open) != 1 || open[0].revision != v2.Revision.V {
		t.Fatalf("releaseSaveIfIdle(v1) prematurely cleared newer hold v2: open=%+v", open)
	}

	saver.mu.Lock()
	saver.holds = append(saver.holds, holdRecord{session: "s-iso", epoch: "ep-replacement", revision: 1})
	saver.mu.Unlock()

	m.Stop()
	open := saver.openHolds("s-iso")
	if len(open) != 1 || open[0].epoch != "ep-replacement" {
		t.Fatalf("Stop() clobbered replacement epoch hold or failed to clear own epoch: open=%+v", open)
	}
}

func TestRegistryStartBindsBeforePublishingAndPublishKeepsCandidatePhase(t *testing.T) {
	t.Run("OnStart_runs_before_monitor_visible", func(t *testing.T) {
		host := newFakeHost()
		host.viewOwn["term-1"] = "s-bind"
		saver := &fakeSaver{}
		r := NewRegistry(host, saver)

		onStartRan := false
		var visibleInRegistry, visibleInWatch bool
		var gotSession protocol.SessionID
		var gotLabel string
		var gotState protocol.SessionState

		m := r.Start(nil, Start{
			Session:  "s-bind",
			Terminal: "term-1",
			Launch: func() Launch {
				return Launch{Known: true, Agent: protocol.SessionAgent("claude"), State: protocol.SessionStateIdle}
			},
			OnStart: func(started *Monitor, initial View) {
				onStartRan = true
				_, visibleInRegistry = r.monitors[started]
				_, visibleInWatch = started.watch.monitors[started]
				gotSession = started.session
				gotLabel = started.label
				gotState = initial.State.V.State
			},
		})
		if !onStartRan {
			t.Fatal("OnStart did not run during Registry.Start")
		}
		if visibleInRegistry || visibleInWatch {
			t.Fatalf("monitor was already visible during OnStart (registry=%v, watch=%v)", visibleInRegistry, visibleInWatch)
		}
		if gotSession != "s-bind" || gotLabel != "s-bind" || gotState != protocol.SessionStateIdle {
			t.Fatalf("OnStart saw session=%q label=%q state=%s, want s-bind / s-bind / idle", gotSession, gotLabel, gotState)
		}
		if got := r.Input("term-1", nil); got != m {
			t.Fatalf("r.Input after Start = %p, want %p", got, m)
		}
	})

	t.Run("publishOrQueue_does_not_apply_unsaved_candidate_after_promotion", func(t *testing.T) {
		host := newFakeHost()
		saver := &fakeSaver{}
		applyCalls := 0
		host.homeFn = func(*Monitor) Home {
			return &fakeHome{
				applyFn: func(View) (bool, func()) {
					applyCalls++
					return true, nil
				},
			}
		}
		r := NewRegistry(host, saver)
		w := &TerminalWatch{terminalID: "term-1", monitors: make(map[*Monitor]struct{})}
		candidate := &Monitor{
			registry:   r,
			watch:      w,
			epoch:      "ep-cand",
			commitGate: make(chan struct{}, 1),
			agent:      protocol.SessionAgent("claude"),
		}
		candidate.home = host.HomeFor(candidate)

		promoted := false
		host.logFn = func(string, ...any) {
			if promoted {
				return
			}
			promoted = true
			r.Start(nil, Start{
				Session:   "s-promoted",
				Terminal:  "term-1",
				Candidate: candidate,
				Launch: func() Launch {
					return Launch{Known: true, Agent: protocol.SessionAgent("claude"), State: protocol.SessionStateLaunching}
				},
			})
		}

		candidate.mu.Lock()
		candidate.input = candidate.freshLaneLocked()
		candidate.state = StateView{State: protocol.SessionStateWorking, Sequence: 1, Cause: "hook_state"}
		view := candidate.viewLocked()
		candidate.mu.Unlock()

		applied, queued := candidate.publishOrQueue(view)
		if !applied || queued != nil {
			t.Fatalf("publishOrQueue = (%v, %v), want (true, nil)", applied, queued)
		}
		if !promoted {
			t.Fatal("candidate promotion hook did not run during publishOrQueue")
		}
		if applyCalls != 0 {
			t.Fatalf("ApplyView called %d times for unsaved candidate publish, want 0", applyCalls)
		}
		saver.mu.Lock()
		saveCalls := saver.saveCalls
		saver.mu.Unlock()
		if saveCalls != 0 {
			t.Fatalf("SaveRuntime called %d times for candidate publish, want 0", saveCalls)
		}
	})
}
