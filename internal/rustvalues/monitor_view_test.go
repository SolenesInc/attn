package rustvalues

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

func value[T any](v T) sessionmonitor.Value[T] { return sessionmonitor.Value[T]{V: v} }

func TestMonitorViews(t *testing.T) {
	at := time.Date(2026, 12, 25, 9, 10, 11, 123456789, time.UTC)
	later := at.Add(time.Minute)
	conversation := func(id string) sessionmonitor.Conversation {
		return sessionmonitor.Conversation{
			ConversationObservation: sessionmonitor.ConversationObservation{NativeID: id, TranscriptPath: "/t/" + id, Forked: true},
			Proposal:                sessionmonitor.ConversationReported, Terminal: "term", Run: "run",
		}
	}
	files := func(path string) sessionmonitor.KeyedSet[string, sessionmonitor.FileReport] {
		return sessionmonitor.KeyedSet[string, sessionmonitor.FileReport]{Entries: map[string]sessionmonitor.FileReport{path: {Sequence: 3, At: at, AwayFromHome: true}}}
	}
	full := sessionmonitor.View{
		Conversation:       value(conversation("one")),
		CostInitialized:    value(true),
		Cost:               sessionmonitor.KeyedSet[string, sessioncost.SourceTotals]{Entries: map[string]sessioncost.SourceTotals{"root": {Root: true, Initialized: true}}},
		Run:                value(uint64(4)),
		UserRun:            value(true),
		LastUserRunAt:      value(at),
		NotificationRun:    value(true),
		NotificationStop:   value(true),
		UserStop:           value(true),
		Overtime:           value(sessionmonitor.Overtime{Since: at}),
		FirstReportAt:      value(at),
		AwaitingHarness:    value(true),
		InitialPromptOwed:  value(true),
		Key:                value(sessionmonitor.Key{Terminal: "term", Conversation: "one"}),
		Epoch:              value("epoch"),
		Revision:           value(uint64(7)),
		Succeeds:           value(sessionmonitor.Key{Terminal: "old", Conversation: "zero"}),
		State:              value(sessionmonitor.StateView{Quiet: true, Origin: sessionmonitor.Origin{Source: "link", Detail: "why", ObservedAt: at}, Cause: "live_signal", Sequence: 9, Touch: true, Broadcast: true, Resolve: true, State: protocol.SessionStateWorking, Since: at, Updated: later, Reason: "busy", Silent: true}),
		Turn:               value(sessionmonitor.TurnStamps{OpenedAt: at, SettledAt: later, SettledBy: sessionmonitor.SettledByAgent, SnoozedUntil: later, AgentAt: at, RequestedAt: at, CaptureAt: at}),
		AutoSettle:         value(sessionmonitor.AutoSettleView{FiresAt: later, Held: true, DismissArmed: true}),
		LastModelRequestAt: value(at),
		LastStepAt:         value(at),
		RunRecord:          value(sessionmonitor.RunRecord{Route: "r", Owner: "o", ID: "i", Sequence: 2, Note: "n", Path: "/p"}),
		Branch:             value(git.BranchInfo{Branch: "main", IsWorktree: true, MainRepo: "/m", Repository: "/r", Origin: "git@x"}),
		PullRequests: sessionmonitor.KeyedSet[string, sessionmonitor.PullRequest]{Entries: map[string]sessionmonitor.PullRequest{
			"https://x/1": {Repository: "a/b", Number: 1, URL: "https://x/1", Sequence: 5},
		}},
		SentFiles:           files("/sent"),
		EditedFiles:         files("/edited"),
		HarnessTitle:        value("harness"),
		TerminalTitle:       value("terminal"),
		LastSeen:            value(at),
		PendingConversation: value(conversation("two")),
		Exit:                value(&sessionmonitor.Exit{LifecycleID: "life", Terminal: "term", Stopped: true, Held: true, Text: "bye", Cols: 80, Rows: 24, Code: 1, Signal: "SIGTERM", At: at}),
		Live:                value(true),
		AssistantWindow:     value(uint64(6)),
		ServerCompletion:    value(int64(8)),
		JudgedThrough:       value(at),
		BackgroundTasks:     value([]sessionmonitor.BackgroundTask{{BackgroundTask: protocol.BackgroundTask{ID: protocol.Ptr("task"), Command: protocol.Ptr("make")}, StartedAt: at}}),
		BackgroundReported:  value(true),
	}
	Matches(t, "../../rust/attn-session-monitor/testdata/views.json", map[string]sessionmonitor.View{"empty": {}, "full": full})
}
