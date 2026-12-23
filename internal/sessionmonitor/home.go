package sessionmonitor

import (
	"context"
	"time"

	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
)

type Home interface {
	ApplyView(View) (applied bool, after func())
	ResolveConversation(View) ConversationOutcome
}

type ConversationOutcomeKind string

const (
	OutcomeBound   ConversationOutcomeKind = "bound"
	OutcomeOpened  ConversationOutcomeKind = "opened"
	OutcomeShows   ConversationOutcomeKind = "shows"
	OutcomeInPlace ConversationOutcomeKind = "in_place"
	OutcomeDropped ConversationOutcomeKind = "dropped"
)

type ConversationOutcome struct {
	Conversation string
	Kind         ConversationOutcomeKind
	Session      protocol.SessionID
	Reason       string
}

type Policy struct {
	ChiefOfStaff       bool
	AutoSettle         AutoSettleSettings
	Headless           bool
	TitlesAllowed      bool
	CrewBound          bool
	Bot                bool
	Routine            bool
	QuietNotifications bool
	ReplaysStates      bool
	Signals            harness.Signals
}

type Launch struct {
	Known                bool
	Agent                protocol.SessionAgent
	Profile              string
	Lifetime             harness.Lifetime
	StartedAt            time.Time
	Directory            string
	Branch               attngit.BranchInfo
	HarnessTitle         string
	State                protocol.SessionState
	StateSince           time.Time
	StateUpdated         time.Time
	LastModelRequestAt   time.Time
	Turn                 TurnStamps
	RunRecord            RunRecord
	Cost                 sessioncost.Checkpoint
	Exit                 *Exit
	Conversation         ConversationObservation
	LastSeen             time.Time
	PendingConversations []SavedConversation
	PullRequests         map[string]PullRequest
	SentFiles            map[string]FileReport
	EditedFiles          map[string]FileReport
	ServerCompletion     int64
	JudgedThrough        time.Time
	Background           Background
	NotificationStop     bool
}

type Background struct {
	Reported bool             `json:"reported"`
	Tasks    []BackgroundTask `json:"tasks,omitempty"`
}

func (m *Monitor) SetPolicy(policy Policy) {
	if m == nil {
		return
	}
	m.mu.Lock()
	m.policy = policy
	m.mu.Unlock()
}

func (m *Monitor) Policy() Policy {
	if m == nil {
		return Policy{}
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.policy
}

func (m *Monitor) Label() string {
	if m == nil {
		return ""
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.label
}

func (m *Monitor) logf(format string, args ...any) { m.registry.host.Logf(format, args...) }

func (m *Monitor) current() bool {
	m.registry.mu.Lock()
	defer m.registry.mu.Unlock()
	_, ok := m.registry.monitors[m]
	return ok
}

func (m *Monitor) Launched(at time.Time) {
	if m == nil {
		return
	}
	m.mu.Lock()
	m.startedAt = at
	if m.judged.observed.IsZero() {
		m.judged = judgedRepliesThrough(at, m.judged.watchedSince)
	}
	m.mu.Unlock()
}

func (m *Monitor) Touch(at time.Time) bool {
	if m == nil {
		return false
	}
	m.mu.Lock()
	m.touchedAt = at
	view := m.viewLocked()
	m.mu.Unlock()
	return m.publish(view)
}

type terminalViews struct {
	owner     string
	terminals []harness.TerminalID
}

func (m *Monitor) SetTerminals(owner string, terminals []harness.TerminalID) {
	if m == nil {
		return
	}
	m.views.Store(&terminalViews{owner: owner, terminals: terminals})
}

func (m *Monitor) terminalViews() terminalViews {
	if views := m.views.Load(); views != nil {
		return *views
	}
	return terminalViews{}
}

func (m *Monitor) primaryTerminalLocked() harness.TerminalID {
	if m.session == "" && m.conversationInput.Terminal != "" {
		return m.conversationInput.Terminal
	}
	current := m.terminalViews()
	views := current.terminals
	if len(views) == 0 && !m.watch.linked {
		views = []harness.TerminalID{m.watch.terminalID}
	}
	var shown []harness.TerminalID
	for _, terminal := range views {
		if m.registry.host.ViewOwner(terminal) == current.owner {
			shown = append(shown, terminal)
		}
	}
	switch len(shown) {
	case 0:
		return ""
	case 1:
		return shown[0]
	}
	live := m.registry.host.LiveTerminals(context.Background())
	for _, terminal := range shown {
		if _, ok := live[terminal]; ok {
			return terminal
		}
	}
	return shown[0]
}
