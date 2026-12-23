package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/sessioncost"

	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionstate"
)

type Key struct {
	Terminal     harness.TerminalID
	Conversation string
}

type Value[T any] struct{ V T }
type KeyedSet[K comparable, V any] struct{ Entries map[K]V }

type FileReport struct {
	Sequence     uint64
	At           time.Time
	AwayFromHome bool `json:",omitempty"`
}

func (r FileReport) Same(other FileReport) bool {
	return r.Sequence == other.Sequence && r.At.Equal(other.At)
}

type PullRequest struct {
	Repository string
	Number     int
	URL        string
	Sequence   uint64
}
type StateView struct {
	Quiet     bool
	Origin    Origin
	Cause     string
	Sequence  uint64
	Touch     bool
	Broadcast bool
	Resolve   bool
	State     protocol.SessionState
	Since     time.Time
	Updated   time.Time
	Reason    string
	// Silent: the run that ended said nothing to the person.
	Silent bool
}

type TurnStamps struct {
	OpenedAt     time.Time
	SettledAt    time.Time
	SettledBy    Settler
	SnoozedUntil time.Time
	AgentAt      time.Time
	RequestedAt  time.Time
	CaptureAt    time.Time
}

type Settler string

const (
	SettledByUser  Settler = "user"
	SettledByAgent Settler = "agent"
	SettledByAttn  Settler = "attn"
)

type AutoSettleView struct {
	FiresAt      time.Time
	Held         bool
	DismissArmed bool
}

type RunRecord struct {
	Route    string
	Owner    string
	ID       string
	Sequence uint64
	Note     string
	Path     string
}

type ConversationObservation struct {
	NativeID       string
	TranscriptPath string
	Forked         bool `json:",omitempty"`
}

type ConversationProposal int

const (
	ConversationObserved ConversationProposal = iota
	ConversationReported
)

type Conversation struct {
	ConversationObservation
	Proposal ConversationProposal
	Terminal harness.TerminalID
	Run      string `json:",omitempty"`
}

type Exit struct {
	LifecycleID string
	Terminal    harness.TerminalID
	Stopped     bool
	Held        bool
	Text        string
	Cols        int
	Rows        int
	Code        int
	Signal      string
	At          time.Time
}

func SameExit(a, b *Exit) bool {
	if a == nil || b == nil {
		return a == b
	}
	x, y := *a, *b
	x.At, y.At = time.Time{}, time.Time{}
	return x == y && a.At.Equal(b.At)
}

type View struct {
	Conversation        Value[Conversation]                        `fact:"session.conversation.changed"`
	CostInitialized     Value[bool]                                `fact:"session.cost.changed"`
	Cost                KeyedSet[string, sessioncost.SourceTotals] `fact:"session.cost.changed"`
	Run                 Value[uint64]                              `fact:"-"`
	UserRun             Value[bool]                                `fact:"session.state.changed"`
	LastUserRunAt       Value[time.Time]                           `fact:"-"`
	NotificationRun     Value[bool]                                `fact:"-"`
	NotificationStop    Value[bool]                                `fact:"-"`
	UserStop            Value[bool]                                `fact:"-"`
	Overtime            Value[Overtime]                            `fact:"-"`
	FirstReportAt       Value[time.Time]                           `fact:"-"`
	AwaitingHarness     Value[bool]                                `fact:"-"`
	InitialPromptOwed   Value[bool]                                `fact:"-"`
	Key                 Value[Key]                                 `fact:"-"`
	Epoch               Value[string]                              `fact:"-"`
	Revision            Value[uint64]                              `fact:"-"`
	Succeeds            Value[Key]                                 `fact:"-"`
	State               Value[StateView]                           `fact:"session.state.changed"`
	Turn                Value[TurnStamps]                          `fact:"session.state.changed"`
	AutoSettle          Value[AutoSettleView]                      `fact:"session.state.changed"`
	LastModelRequestAt  Value[time.Time]                           `fact:"session.model_request.started"`
	LastStepAt          Value[time.Time]                           `fact:"-"`
	RunRecord           Value[RunRecord]                           `fact:"session.state.changed"`
	Branch              Value[attngit.BranchInfo]                  `fact:"session.branch.changed"`
	PullRequests        KeyedSet[string, PullRequest]              `fact:"session.pull_request.changed"`
	SentFiles           KeyedSet[string, FileReport]               `fact:"-"`
	EditedFiles         KeyedSet[string, FileReport]               `fact:"-"`
	HarnessTitle        Value[string]                              `fact:"session.renamed"`
	TerminalTitle       Value[string]                              `fact:"session.title.changed"`
	LastSeen            Value[time.Time]                           `fact:"-"`
	PendingConversation Value[Conversation]                        `fact:"-"`
	Exit                Value[*Exit]                               `fact:"session.pty.exited"`
	Live                Value[bool]                                `fact:"session.live.changed"`
	AssistantWindow     Value[uint64]                              `fact:"session.assistant_window.changed"`
	ServerCompletion    Value[int64]                               `fact:"-"`
	JudgedThrough       Value[time.Time]                           `fact:"-"`
	BackgroundTasks     Value[[]BackgroundTask]                    `fact:"-"`
	BackgroundReported  Value[bool]                                `fact:"-"`
}

type BackgroundTask struct {
	protocol.BackgroundTask
	StartedAt time.Time
}

func (m *Monitor) viewLocked() View {
	m.revision++
	return m.snapshotLocked()
}

func (m *Monitor) snapshotLocked() View {
	auto := AutoSettleView{DismissArmed: m.dismissal != autoSettleDismissalOff}
	if timer := m.autoSettle; timer != nil {
		if timer.phase == autoSettleCounting {
			auto.FiresAt = timer.firesAt
		} else {
			auto.Held = timer.visible()
		}
	}
	state := m.state
	state.Reason = m.reason
	m.watch.mu.Lock()
	process := m.watch.terminal.Process
	live := m.exit == nil && (process == nil || process.Claim != sessionstate.ClaimExited)
	m.watch.mu.Unlock()
	_, userRun := m.input.currentUserRunLocked()
	return View{
		Conversation:        Value[Conversation]{m.conversationInput},
		Succeeds:            Value[Key]{m.succeeds},
		CostInitialized:     Value[bool]{m.costInitialized},
		Cost:                KeyedSet[string, sessioncost.SourceTotals]{Entries: m.costTotals},
		Key:                 Value[Key]{m.keyLocked()},
		Epoch:               Value[string]{m.epoch},
		Revision:            Value[uint64]{m.revision},
		State:               Value[StateView]{state},
		Turn:                Value[TurnStamps]{m.turn},
		AutoSettle:          Value[AutoSettleView]{auto},
		LastModelRequestAt:  Value[time.Time]{m.lastModelRequestAt},
		LastStepAt:          Value[time.Time]{m.lastStepAt},
		RunRecord:           Value[RunRecord]{m.runRecord},
		FirstReportAt:       Value[time.Time]{m.firstReportAt},
		AwaitingHarness:     Value[bool]{m.awaitingHarness},
		InitialPromptOwed:   Value[bool]{m.evidence.InitialPromptOwed},
		Run:                 Value[uint64]{m.input.epoch},
		UserRun:             Value[bool]{userRun},
		LastUserRunAt:       Value[time.Time]{m.input.lastUserRunAt},
		NotificationRun:     Value[bool]{m.quietNotificationRunLocked()},
		NotificationStop:    Value[bool]{m.notificationStopLocked()},
		UserStop:            Value[bool]{m.runs.userStop},
		Overtime:            Value[Overtime]{m.runs.overtime},
		Branch:              Value[attngit.BranchInfo]{m.branch},
		PullRequests:        KeyedSet[string, PullRequest]{Entries: m.pullRequests},
		SentFiles:           KeyedSet[string, FileReport]{Entries: m.sentFiles},
		EditedFiles:         KeyedSet[string, FileReport]{Entries: m.editedFiles},
		HarnessTitle:        Value[string]{m.harnessTitle},
		TerminalTitle:       Value[string]{m.terminalTitle},
		LastSeen:            Value[time.Time]{m.touchedAt},
		PendingConversation: Value[Conversation]{m.pendingHeadLocked()},
		Exit:                Value[*Exit]{m.exit},
		Live:                Value[bool]{live},
		AssistantWindow:     Value[uint64]{m.windowRevision},
		ServerCompletion:    Value[int64]{m.completions.applied},
		JudgedThrough:       Value[time.Time]{m.judged.applied},
		BackgroundTasks:     Value[[]BackgroundTask]{m.backgroundTasks},
		BackgroundReported:  Value[bool]{m.backgroundReported},
	}
}

func (m *Monitor) keyLocked() Key {
	conversation := m.conversation
	if conversation == "" {
		conversation = m.localConversation
	}
	return Key{Terminal: m.watch.terminalID, Conversation: conversation}
}

func (m *Monitor) changeStateLocked(state string, cause Cause, request, now time.Time) bool {
	driver, linked := cause.(LinkTurn)
	if linked {
		if !m.takeLinkTurnLocked(driver) {
			return false
		}
		if m.linkRests {
			m.linkRests, m.reason = false, ""
		}
		if request.After(m.lastModelRequestAt) {
			m.lastModelRequestAt = request
		}
	}
	if !Resolved(cause) {
		m.unseenRun = sessionstate.Resolution{}
	}
	effects, _ := EffectsOf(cause)
	m.state = StateView{Sequence: m.state.Sequence + 1, Touch: effects.Touch, Broadcast: effects.Broadcast, Resolve: !Resolved(cause), State: protocol.SessionState(state), Since: now, Updated: now, Reason: m.reason, Silent: driver.Silent}
	return true
}
