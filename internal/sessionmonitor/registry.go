package sessionmonitor

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"math"
	"strconv"
	"sync"
	"sync/atomic"
	"time"

	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/sessionstate"
	"github.com/victorarias/attn/internal/statetrace"
	"github.com/victorarias/attn/internal/stepclock"
)

type Life interface {
	Go(name string, fn func()) bool
	Do(name string, fn func()) bool
	AfterFunc(name string, delay time.Duration, fn func()) stepclock.Timer
	Context() context.Context
	Done() <-chan struct{}
	Ended() bool
}

type Host interface {
	Life
	Clock() *stepclock.Clock
	Logf(format string, args ...any)
	Debug() bool
	HomeFor(*Monitor) Home
	Classify(ctx context.Context, request ClassifyRequest) (string, error)
	ReadBranch(ctx context.Context, directory string) (*attngit.BranchInfo, error)
	ReadScreen(ctx context.Context, terminal harness.TerminalID) (string, error)

	LiveTerminals(ctx context.Context) map[harness.TerminalID]struct{}
	ViewOwner(harness.TerminalID) string
	Input(ctx context.Context, terminal harness.TerminalID, data []byte) error
	PlaceInput(ctx context.Context, terminal harness.TerminalID, data []byte, within time.Duration) error
	Conversation(harness.SessionFacts) harness.Conversation
	LocateTranscript(ref harness.ConversationRef) string
	Adapter(session harness.SessionID, agent harness.ID) harness.Adapter
	NoteKey(terminal harness.TerminalID, at time.Time)
	LastKey(terminal harness.TerminalID) time.Time
	EnqueueTitle(m *Monitor, conversation, source string) error
	ConversationApplied(*Monitor, ConversationOutcome)
	RunEnded(*Monitor, Run)
}

type ClassifyRequest struct {
	Session   protocol.SessionID
	Profile   string
	Agent     protocol.SessionAgent
	Directory string
	Text      string
	Timeout   time.Duration
}

type TerminalWatch struct {
	mu         sync.Mutex
	terminalID harness.TerminalID
	linked     bool
	terminal   sessionstate.TerminalEvidence
	monitors   map[*Monitor]struct{}
}

type Monitor struct {
	mu                   sync.Mutex
	session              protocol.SessionID
	stopped              bool
	commitGate           chan struct{}
	saveMu               sync.Mutex
	saved                savedView
	appliedRevision      uint64
	completions          serverCompletions
	judged               judgedReplies
	reacted              View
	appliedState         uint64
	registry             *Registry
	home                 Home
	label                string
	initialized          bool
	policy               Policy
	agent                protocol.SessionAgent
	profile              string
	startedAt            time.Time
	epoch                string
	revision             uint64
	state                StateView
	runRecord            RunRecord
	turn                 TurnStamps
	lastModelRequestAt   time.Time
	lastStepAt           time.Time
	firstReportAt        time.Time
	awaitingHarness      bool
	folderTrustRead      stepclock.Timer
	wakeTimer            stepclock.Timer
	watch                *TerminalWatch
	conversationInput    Conversation
	succeeds             Key
	conversation         string
	localConversation    string
	directory            string
	branch               attngit.BranchInfo
	pullRequests         map[string]PullRequest
	sentFiles            map[string]FileReport
	editedFiles          map[string]FileReport
	backgroundTasks      []BackgroundTask
	backgroundReported   bool
	launches             map[string]time.Time
	harnessTitle         string
	terminalTitle        string
	exit                 *Exit
	costInitialized      bool
	cost                 map[string]*sessioncost.Source
	costTotals           map[string]sessioncost.SourceTotals
	costOwners           map[string]costOwner
	evidence             sessionstate.ConversationEvidence
	resolveAt            time.Time
	resolvePending       bool
	unseenRun            sessionstate.Resolution
	dwell                *dwellPending
	reason               string
	compactedFrom        protocol.SessionState
	linkRests            bool
	trace                *statetrace.Ring
	classifiedTurn       string
	classifyingTurn      string
	forcedStop           time.Time
	silence              stepclock.Timer
	input                *lane
	runs                 runRecorder
	autoSettle           *autoSettleTimer
	dismissal            autoSettleDismissal
	activityAt           time.Time
	transcriptWatch      *transcriptWatcher
	finalUsage           []func()
	lastWatcherDone      chan struct{}
	usageRuns            int
	usageIdle            chan struct{}
	usageDrains          int
	usageClosed          bool
	queuedConversation   *ConversationObservation
	pendingConversations []pendingConversation
	pendingSession       protocol.SessionID
	conversationApplying *conversationApply
	pendingDirty         bool
	titleAttempted       bool
	titleInitialPrompt   *[sha256.Size]byte
	owedInitialPrompt    string
	launchGate           *launchGate
	touchedAt            time.Time
	views                atomic.Pointer[terminalViews]
	lifetime             harness.Lifetime
	windowRevision       uint64
}

type Evidence struct {
	sessionstate.TerminalEvidence
	sessionstate.ConversationEvidence
}

func (e *Evidence) ClearProgramStatus() {
	sessionstate.ClearProgramStatus(&e.TerminalEvidence, &e.ConversationEvidence)
}

type Registry struct {
	host          Host
	saver         Saver
	mu            sync.Mutex
	watches       map[harness.TerminalID]*TerminalWatch
	monitors      map[*Monitor]struct{}
	wake          chan func()
	resolverEnded atomic.Bool
	closed        atomic.Bool
	inputs        map[harness.TerminalID]*Monitor
	owners        map[harness.TerminalID]*Monitor
	nextLocal     uint64
}

func NewRegistry(host Host, saver Saver) *Registry {
	return &Registry{host: host, saver: saver, watches: make(map[harness.TerminalID]*TerminalWatch), monitors: make(map[*Monitor]struct{}), wake: make(chan func(), 1), inputs: make(map[harness.TerminalID]*Monitor), owners: make(map[harness.TerminalID]*Monitor)}
}

type Start struct {
	Session      protocol.SessionID
	Terminal     harness.TerminalID
	Conversation string
	Linked       bool
	Candidate    *Monitor
	Saved        View
	FreshCost    bool
	Launch       func() Launch
	Policy       Policy
	OnStart      func(*Monitor, View)
}

func (r *Registry) Reuse(previous *Monitor, start Start) bool {
	if start.Candidate != nil && previous != start.Candidate {
		return false
	}
	if previous == nil {
		return false
	}
	previous.mu.Lock()
	defer previous.mu.Unlock()
	if previous.watch.terminalID != start.Terminal {
		return false
	}
	if (start.Conversation == "" && !start.Linked) || previous.conversation == start.Conversation {
		previous.initializeLocked(start)
		return true
	}
	if previous.conversation == "" && start.Conversation != "" {
		previous.conversation = start.Conversation
		previous.initializeLocked(start)
		return true
	}
	return false
}

func (r *Registry) Start(previous *Monitor, start Start) *Monitor {
	r.mu.Lock()
	defer r.mu.Unlock()
	if previous != nil {
		r.forgetLocked(previous)
	}
	var w *TerminalWatch
	if !start.Linked {
		w = r.watches[start.Terminal]
	}
	if w == nil && start.Candidate != nil {
		w = start.Candidate.watch
	}
	if w == nil {
		w = &TerminalWatch{terminalID: start.Terminal, linked: start.Linked, monitors: make(map[*Monitor]struct{})}
	}
	if !start.Linked {
		r.watches[start.Terminal] = w
	}
	r.nextLocal++
	m := start.Candidate
	if m == nil {
		m = &Monitor{registry: r, epoch: rand.Text(), commitGate: make(chan struct{}, 1)}
		m.home = r.host.HomeFor(m)
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	m.succeeds = Key{}
	m.watch, m.conversation, m.localConversation = w, start.Conversation, "local:"+strconv.FormatUint(r.nextLocal, 10)
	m.session = start.Session
	m.label = string(start.Session)
	m.SetTerminals(string(start.Session), m.terminalViews().terminals)
	if m.pendingSession == "" {
		m.pendingSession = start.Session
	}
	if start.Candidate == nil {
		launch := m.initializeLocked(start)
		m.input = m.freshLaneLocked()
		m.input.stoppedAfterNotification = launch.NotificationStop
		m.saved.cost = sessioncost.Checkpoint{Initialized: m.costInitialized, Sources: m.cost}
	} else {
		m.policy = start.Policy
		launch := start.Launch()
		m.lifetime = launch.Lifetime
		if m.turn == (TurnStamps{}) || !launch.Turn.SnoozedUntil.IsZero() {
			m.turn = launch.Turn
			if m.snoozedLocked() {
				m.openTurnLocked(r.host.Clock().Wall(), false)
			}
		}
		m.loadCostLocked(launch.Cost)
		m.completions.restoreLocked(launch.ServerCompletion)
		m.saved.cost = launch.Cost
		m.costInitialized = m.costInitialized || start.FreshCost
		if !m.policy.TitlesAllowed {
			m.harnessTitle = launch.HarnessTitle
		}
	}
	initial := m.snapshotLocked()
	if start.Candidate == nil {
		m.saved.view = initial
		m.saved.force = false
	} else {
		m.saved.view = start.Saved
		m.saved.force = true
		m.appliedRevision = 0
	}
	if start.OnStart != nil {
		start.OnStart(m, initial)
	}
	w.monitors[m] = struct{}{}
	r.monitors[m] = struct{}{}
	return m
}

func (m *Monitor) Arm() {
	if m == nil {
		return
	}
	m.mu.Lock()
	deadline, key := m.turn.SnoozedUntil, m.keyLocked()
	if deadline.IsZero() || deadline.After(m.registry.host.Clock().Now()) {
		m.armWakeLocked()
		m.mu.Unlock()
		return
	}
	m.stopWakeLocked()
	m.mu.Unlock()
	m.wakeAtDeadline(key, deadline)
}

func (m *Monitor) Home() Home { return m.home }

func (m *Monitor) Snapshot() View {
	if m == nil {
		return View{}
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.snapshotLocked()
}

func (m *Monitor) LiveView(session protocol.SessionID) (View, bool) {
	if m == nil {
		return View{}, false
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.snapshotLocked(), m.session == session && !m.stopped
}

func (m *Monitor) TakeUserSubmit(previous *Monitor) {
	if m == nil {
		return
	}
	previous.mu.Lock()
	typed := previous.input.userSubmit
	previous.input.userSubmit = false
	previous.mu.Unlock()
	if typed {
		m.mu.Lock()
		m.input.userSubmit = true
		m.mu.Unlock()
	}
}

func (m *Monitor) initializeLocked(start Start) Launch {
	m.policy = start.Policy
	if m.initialized {
		return Launch{}
	}
	launch := start.Launch()
	m.agent = launch.Agent
	m.profile = launch.Profile
	m.lifetime = launch.Lifetime
	m.startedAt = launch.StartedAt
	m.directory = launch.Directory
	m.branch = launch.Branch
	m.harnessTitle = launch.HarnessTitle
	m.state = StateView{State: launch.State, Since: launch.StateSince, Updated: launch.StateUpdated}
	m.followStateForOvertimeLocked()
	m.lastModelRequestAt = launch.LastModelRequestAt
	m.turn = launch.Turn
	m.runRecord = launch.RunRecord
	m.loadCostLocked(launch.Cost)
	m.exit = launch.Exit
	m.conversationInput = Conversation{ConversationObservation: launch.Conversation}
	m.touchedAt = launch.LastSeen
	for _, pending := range launch.PendingConversations {
		m.pendingConversations = append(m.pendingConversations, pendingConversation{SavedConversation: pending})
	}
	m.completions = serverCompletions{observed: launch.ServerCompletion, applied: launch.ServerCompletion}
	m.judged = judgedRepliesThrough(launch.JudgedThrough, m.registry.host.Clock().Wall())
	m.pullRequests = launch.PullRequests
	m.sentFiles = launch.SentFiles
	m.editedFiles = launch.EditedFiles
	m.backgroundReported, m.backgroundTasks = launch.Background.Reported, launch.Background.Tasks
	m.initialized = launch.Known
	return launch
}

func (m *Monitor) Forget() {
	if m == nil {
		return
	}
	r := m.registry
	m.Stop()
	r.mu.Lock()
	r.forgetLocked(m)
	r.mu.Unlock()
	r.rearm()
}

func (r *Registry) forgetLocked(m *Monitor) {
	w := m.watch
	delete(r.monitors, m)
	if w == nil {
		return
	}
	delete(w.monitors, m)
	if len(w.monitors) == 0 && r.watches[w.terminalID] == w {
		delete(r.watches, w.terminalID)
	}
}

func (r *Registry) each() []*Monitor {
	r.mu.Lock()
	defer r.mu.Unlock()
	monitors := make([]*Monitor, 0, len(r.monitors))
	for m := range r.monitors {
		monitors = append(monitors, m)
	}
	return monitors
}

func (m *Monitor) Stop() {
	if m == nil {
		return
	}
	m.refuseUsage()
	m.FinishUsage()
	m.lockCommit()
	m.mu.Lock()
	lane := m.input
	lane.stopLocked()
	if m.autoSettle != nil {
		m.autoSettle.timer.Stop()
		m.autoSettle = nil
	}
	if m.silence != nil {
		m.silence.Stop()
		m.silence = nil
	}
	m.clearDwellLocked()
	if m.wakeTimer != nil {
		m.wakeTimer.Stop()
		m.wakeTimer = nil
	}
	m.stopFolderTrustReadLocked()
	m.endOvertimeLocked()
	m.resolvePending = false
	m.stopped = true
	m.stopSaveRetryLocked()
	epoch := m.epoch
	m.mu.Unlock()
	after := m.releaseSaveLocked(View{Epoch: Value[string]{V: epoch}, Revision: Value[uint64]{V: math.MaxUint64}})
	m.unlockCommit()
	runAfter(after)
}

func (r *Registry) rearm() {
	resolved := r.host.Clock().Hold()
	select {
	case r.wake <- resolved:
	default:
		resolved()
	}
	if r.resolverEnded.Load() {
		r.dropWake()
	}
}

func (r *Registry) Close() {
	r.closed.Store(true)
	monitors := r.each()
	lanes := make([]*lane, 0, len(monitors))
	for _, m := range monitors {
		m.mu.Lock()
		lanes = append(lanes, m.input)
		if m.silence != nil {
			m.silence.Stop()
			m.silence = nil
		}
		m.mu.Unlock()
	}
	for _, lane := range lanes {
		lane.mu.Lock()
		lane.stopLocked()
		lane.mu.Unlock()
	}
	for _, m := range monitors {
		m.lockCommit()
		m.mu.Lock()
		epoch := m.epoch
		m.mu.Unlock()
		after := m.releaseSaveLocked(View{Epoch: Value[string]{V: epoch}, Revision: Value[uint64]{V: math.MaxUint64}})
		m.unlockCommit()
		runAfter(after)
	}
}

type launchGate struct {
	owner   string
	run     string
	route   string
	replays []func()
	exit    *ptybackend.ExitInfo
}
