package daemon_test

import (
	"reflect"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/foldertrust"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/hooks"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/rustvalues"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

func TestTheAgentLaunchOfTheRustDaemon(t *testing.T) {
	at := func(second int64) time.Time { return time.Unix(1_800_000_000+second, 5_000_000).UTC() }
	turn := sessionmonitor.TurnStamps{
		OpenedAt: at(1), SettledAt: at(2), SettledBy: sessionmonitor.SettledByUser, SnoozedUntil: at(3),
		AgentAt: at(4), RequestedAt: at(5), CaptureAt: at(6),
	}
	seen := sessionmonitor.ConversationObservation{NativeID: "c-1", TranscriptPath: "/t/c-1.jsonl", Forked: true}
	report := map[string]sessionmonitor.FileReport{"/a": {Sequence: 3, At: at(7), AwayFromHome: true}, "/b": {Sequence: 4}}
	full := daemon.AgentLaunch{
		Context:          hooks.Launch{Garden: true, GardenBeds: "attn", Settings: []string{"garden_enabled"}, Bot: hooks.LaunchBot{ID: "b-1"}},
		AwarenessDirs:    []string{"/crew/ada"},
		InitialPrompt:    "add a discount",
		Lifetime:         harness.InServer,
		PreviousLifetime: harness.InTerminal,
		Profile:          "p-1",
		Owner:            "plug",
		Kind:             harness.Terminal,
		Monitor: sessionmonitor.Launch{
			Known: true, Agent: "claude", Profile: "p-1", Lifetime: harness.InTerminal, StartedAt: at(8), Directory: "/shop",
			Branch:       attngit.BranchInfo{Branch: "work", IsWorktree: true, MainRepo: "/main", Repository: "o/r", Origin: "git@github.com:o/r.git"},
			HarnessTitle: "Discounts", State: protocol.SessionStateWorking, StateSince: at(9), StateUpdated: at(10), LastModelRequestAt: at(11),
			Turn:         turn,
			RunRecord:    sessionmonitor.RunRecord{Route: "r", Owner: "plug", ID: "run-1", Sequence: 12, Note: `{"thread":7}`, Path: "/t/run-1"},
			Cost:         sessioncost.Checkpoint{Initialized: true, Sources: map[string]*sessioncost.Source{"main": {Root: true, Cursor: "9"}}},
			Exit:         &sessionmonitor.Exit{LifecycleID: "run-0", Terminal: "t-1", Stopped: true, Held: true, Text: "bye", Cols: 80, Rows: 24, Code: 42, Signal: "SIGTERM", At: at(13)},
			Conversation: seen,
			LastSeen:     at(14),
			PendingConversations: []sessionmonitor.SavedConversation{{
				Conversation: sessionmonitor.Conversation{ConversationObservation: seen, Proposal: sessionmonitor.ConversationReported, Terminal: "t-1", Run: "run-1"},
				Progress:     &sessionmonitor.ConversationProgress{State: protocol.SessionStateIdle, Since: at(15), Turn: turn},
			}},
			PullRequests:     map[string]sessionmonitor.PullRequest{"o/r#1": {Repository: "o/r", Number: 1, URL: "https://github.com/o/r/pull/1", Sequence: 5}},
			SentFiles:        report,
			EditedFiles:      report,
			ServerCompletion: 6,
			JudgedThrough:    at(16),
			Background:       sessionmonitor.Background{Reported: true, Tasks: []sessionmonitor.BackgroundTask{{BackgroundTask: protocol.BackgroundTask{ID: protocol.Ptr("bg-1")}, StartedAt: at(17)}}},
			NotificationStop: true,
		},
		InstallWorkflowSkill: true,
		RequireWorkflowSkill: true,
		InstallAttnStack:     true,
		AddedTerminal:        true,
		FreshCost:            true,
		StartedAt:            at(18),
		WorkedFolders:        foldertrust.Worked{Directories: []string{"/shop"}, Origins: []string{"git@github.com:o/r.git"}},
		KeepsFailedStart:     true,
	}
	for _, of := range []reflect.Value{reflect.ValueOf(full), reflect.ValueOf(full.Monitor)} {
		for i := range of.NumField() {
			if of.Field(i).IsZero() {
				t.Errorf("%s.%s has no value for the Rust daemon to read", of.Type(), of.Type().Field(i).Name)
			}
		}
	}
	rustvalues.Matches(t, "../../rust/attnd/testdata/agent_launch.json", map[string]daemon.AgentLaunch{"full": full, "empty": {}})
}
