package store

import (
	"path/filepath"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
)

func openBundleTestStore(t *testing.T) (*Store, protocol.SessionID) {
	t.Helper()
	s, err := NewWithDB(filepath.Join(t.TempDir(), "attn.db"))
	if err != nil {
		t.Fatalf("NewWithDB: %v", err)
	}
	t.Cleanup(func() { _ = s.Close() })
	id := protocol.SessionID("bundle-session")
	s.Add(&protocol.Session{
		ID:        id,
		Label:     "bundle",
		Directory: t.TempDir(),
		Agent:     "claude",
		State:     protocol.SessionStateLaunching,
		Kind:      protocol.SessionKindTerminal,
	}, "")
	return s, id
}

func testCostCheckpoint(inputTokens int64) sessioncost.Checkpoint {
	return sessioncost.Checkpoint{
		Initialized: true,
		Sources: map[string]*sessioncost.Source{
			"transcript": {
				Initialized: true,
				Root:        true,
				Ledger: sessioncost.Ledger{
					sessioncost.NewLedgerKey("claude-sonnet", ""): {InputTokens: inputTokens, OutputTokens: 5},
				},
			},
		},
	}
}

func totalInputTokens(cp sessioncost.Checkpoint) int64 {
	var total int64
	for _, usage := range cp.Usage().Ledger {
		total += usage.InputTokens
	}
	return total
}

func TestSaveSessionRuntimeBundleCommitsAllFieldsAtomically(t *testing.T) {
	s, id := openBundleTestStore(t)
	now := time.Date(2026, 12, 21, 12, 0, 0, 0, time.UTC)
	reports := `{"sent":{"README.md":{"Sequence":1}}}`
	cost := testCostCheckpoint(120)
	var callbackSeqs []int64

	written, seqs, err := s.SaveSessionRuntimeBundle(id, SessionRuntimeBundle{
		Runtime: &SessionRuntimeState{
			Live:         true,
			State:        protocol.SessionStateWaitingInput,
			Since:        now,
			Updated:      now,
			Branch:       git.BranchInfo{Branch: "main"},
			HarnessTitle: "Review PR",
		},
		Cost: &SessionCostWrite{Checkpoint: cost, Durable: true},
		ExitScreen: &SessionExitWrite{
			Screen: SessionExitScreen{SessionID: id, Text: "bye", Cols: 80, Rows: 24, ExitCode: 1, ExitSignal: "TERM"},
			At:     now,
		},
		FileReports: &reports,
	}, []BusEvent{
		{Name: "session.live.changed", Subject: string(id), Payload: `{"snapshot":{"live":true}}`},
		{Name: "session.state.changed", Subject: string(id), Payload: `{"snapshot":{"state":"waiting_input"}}`},
	}, now, func(factSeqs []int64) {
		callbackSeqs = append([]int64(nil), factSeqs...)
	})
	if err != nil {
		t.Fatalf("SaveSessionRuntimeBundle: %v", err)
	}
	if !written {
		t.Fatal("written = false, want true")
	}
	if len(seqs) != 2 || len(callbackSeqs) != 2 || callbackSeqs[0] != seqs[0] || callbackSeqs[1] != seqs[1] {
		t.Fatalf("factSeqs = %v, callbackSeqs = %v; want 2 matching seqs", seqs, callbackSeqs)
	}

	got := s.Get(id)
	if got == nil || got.State != protocol.SessionStateWaitingInput || protocol.Deref(got.Branch) != "main" {
		t.Fatalf("stored session = %+v, want state=waiting_input branch=main", got)
	}
	recs := s.SessionRuntimeRecords(id)
	if !recs.Live || recs.FileReports != reports {
		t.Fatalf("runtime records = %+v, want live=true file_reports=%q", recs, reports)
	}
	cp, err := s.SessionCostCheckpoint(id)
	if err != nil || !cp.Initialized || totalInputTokens(cp) != 120 {
		t.Fatalf("cost checkpoint = %+v (err=%v), want 120 input tokens", cp, err)
	}
	exit := s.GetSessionExitScreen(id)
	if exit == nil || exit.Text != "bye" || exit.ExitCode != 1 || exit.ExitSignal != "TERM" {
		t.Fatalf("exit screen = %+v, want bye code=1 signal=TERM", exit)
	}
	events, err := s.BusEventsSince(0, 10)
	if err != nil || len(events) != 2 {
		t.Fatalf("bus events = %+v (err=%v), want 2", events, err)
	}
}

func TestSaveSessionRuntimeBundleSatelliteOnlyCommitsAndInvokesOnCommit(t *testing.T) {
	s, id := openBundleTestStore(t)
	t0 := time.Date(2026, 12, 21, 12, 0, 0, 0, time.UTC)
	if !s.SaveSessionRuntime(id, SessionRuntimeState{
		Live:    true,
		State:   protocol.SessionStateWorking,
		Since:   t0,
		Updated: t0,
	}) {
		t.Fatal("initial SaveSessionRuntime failed")
	}

	t1 := t0.Add(time.Minute)
	reports := `{"edited":{"a.go":{"Sequence":2}}}`
	cost := testCostCheckpoint(300)
	committed := false
	written, seqs, err := s.SaveSessionRuntimeBundle(id, SessionRuntimeBundle{
		Cost: &SessionCostWrite{Checkpoint: cost, Durable: true},
		ExitScreen: &SessionExitWrite{
			Screen: SessionExitScreen{SessionID: id, Text: "done", Cols: 100, Rows: 40, ExitCode: 0},
			At:     t1,
		},
		FileReports: &reports,
	}, nil, t1, func(factSeqs []int64) {
		committed = true
		if len(factSeqs) != 0 {
			t.Errorf("unexpected factSeqs %v for satellite-only write", factSeqs)
		}
	})
	if err != nil || !written || len(seqs) != 0 || !committed {
		t.Fatalf("satellite-only write = (written=%t seqs=%v err=%v committed=%t), want written=true committed=true", written, seqs, err, committed)
	}
	if got := s.Get(id); got == nil || got.State != protocol.SessionStateWorking {
		t.Fatalf("session state after satellite-only write = %+v, want working preserved", got)
	}
	if recs := s.SessionRuntimeRecords(id); !recs.Live || recs.FileReports != reports {
		t.Fatalf("runtime records = %+v, want live=true file_reports=%q", recs, reports)
	}
	if cp, err := s.SessionCostCheckpoint(id); err != nil || totalInputTokens(cp) != 300 {
		t.Fatalf("cost = %+v (err=%v), want 300 input tokens", cp, err)
	}
	if exit := s.GetSessionExitScreen(id); exit == nil || exit.Text != "done" || exit.Cols != 100 {
		t.Fatalf("exit screen = %+v, want done cols=100", exit)
	}
}

func TestSaveSessionRuntimeBundleRollsBackAllOnFailure(t *testing.T) {
	s, id := openBundleTestStore(t)
	t0 := time.Date(2026, 12, 21, 12, 0, 0, 0, time.UTC)
	initialReports := `{"sent":{"old.md":{"Sequence":1}}}`
	initialCost := testCostCheckpoint(50)
	if _, _, err := s.SaveSessionRuntimeBundle(id, SessionRuntimeBundle{
		Runtime: &SessionRuntimeState{
			Live:    true,
			State:   protocol.SessionStateWorking,
			Since:   t0,
			Updated: t0,
			Branch:  git.BranchInfo{Branch: "base"},
		},
		Cost:        &SessionCostWrite{Checkpoint: initialCost, Durable: true},
		FileReports: &initialReports,
	}, nil, t0, nil); err != nil {
		t.Fatalf("initial bundle commit: %v", err)
	}

	if _, err := s.home.db.Exec(`CREATE TRIGGER fail_bus_insert BEFORE INSERT ON bus_events BEGIN SELECT RAISE(ABORT, 'injected bus failure'); END;`); err != nil {
		t.Fatalf("create trigger: %v", err)
	}

	t1 := t0.Add(time.Minute)
	newReports := `{"sent":{"new.md":{"Sequence":2}}}`
	newCost := testCostCheckpoint(999)
	called := false
	written, seqs, err := s.SaveSessionRuntimeBundle(id, SessionRuntimeBundle{
		Runtime: &SessionRuntimeState{
			Live:    false,
			State:   protocol.SessionStateRecoverable,
			Since:   t1,
			Updated: t1,
			Branch:  git.BranchInfo{Branch: "broken"},
		},
		Cost: &SessionCostWrite{Checkpoint: newCost, Durable: true},
		ExitScreen: &SessionExitWrite{
			Screen: SessionExitScreen{SessionID: id, Text: "crash", Cols: 80, Rows: 24, ExitCode: 2},
			At:     t1,
		},
		FileReports: &newReports,
	}, []BusEvent{
		{Name: "session.state.changed", Subject: string(id)},
	}, t1, func([]int64) {
		called = true
	})
	if err == nil {
		t.Fatal("expected SaveSessionRuntimeBundle to fail on bus_events trigger")
	}
	if written || len(seqs) != 0 || called {
		t.Fatalf("failed bundle = (written=%t seqs=%v onCommit=%t), want false/empty/false", written, seqs, called)
	}

	got := s.Get(id)
	if got == nil || got.State != protocol.SessionStateWorking || protocol.Deref(got.Branch) != "base" {
		t.Fatalf("after rollback session = %+v, want working on base", got)
	}
	if recs := s.SessionRuntimeRecords(id); !recs.Live || recs.FileReports != initialReports {
		t.Fatalf("after rollback runtime records = %+v, want live=true file_reports=%q", recs, initialReports)
	}
	if cp, err := s.SessionCostCheckpoint(id); err != nil || totalInputTokens(cp) != 50 {
		t.Fatalf("after rollback cost checkpoint = %+v (err=%v), want original 50 input tokens", cp, err)
	}
	if exit := s.GetSessionExitScreen(id); exit != nil {
		t.Fatalf("after rollback exit screen = %+v, want nil", exit)
	}
	if events, err := s.BusEventsSince(0, 10); err != nil || len(events) != 0 {
		t.Fatalf("after rollback bus events = %+v (err=%v), want 0", events, err)
	}
}

func TestSaveSessionRuntimeBundleSkipsClosedSession(t *testing.T) {
	s, id := openBundleTestStore(t)
	now := time.Date(2026, 12, 21, 12, 0, 0, 0, time.UTC)
	s.Remove(id)

	reports := `{"sent":{"closed.md":{"Sequence":1}}}`
	called := false
	written, seqs, err := s.SaveSessionRuntimeBundle(id, SessionRuntimeBundle{
		Runtime: &SessionRuntimeState{
			Live:    false,
			State:   protocol.SessionStateIdle,
			Since:   now,
			Updated: now,
		},
		Cost: &SessionCostWrite{Checkpoint: testCostCheckpoint(10), Durable: true},
		ExitScreen: &SessionExitWrite{
			Screen: SessionExitScreen{SessionID: id, Text: "gone", Cols: 80, Rows: 24, ExitCode: 0},
			At:     now,
		},
		FileReports: &reports,
	}, []BusEvent{
		{Name: "session.state.changed", Subject: string(id)},
	}, now, func([]int64) {
		called = true
	})
	if err != nil {
		t.Fatalf("closed session bundle err = %v, want nil", err)
	}
	if written || len(seqs) != 0 || called {
		t.Fatalf("closed session bundle = (written=%t seqs=%v onCommit=%t), want false/empty/false", written, seqs, called)
	}
	if exit := s.GetSessionExitScreen(id); exit != nil {
		t.Fatalf("closed session exit screen = %+v, want nil", exit)
	}
	if events, err := s.BusEventsSince(0, 10); err != nil || len(events) != 0 {
		t.Fatalf("closed session bus events = %+v (err=%v), want 0", events, err)
	}
}
