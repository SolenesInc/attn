package sessionmonitor

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/sessionstate"
)

func TestServerWorkingAfterApprovalSupersedesPendingApproval(t *testing.T) {
	base := time.Date(2026, 12, 16, 12, 0, 0, 0, time.UTC)
	policy := sessionstate.Policy{
		HeartbeatTTL:         time.Second,
		HeartbeatSettleAfter: 5 * time.Second,
		StaleAfter:           60 * time.Second,
		StuckAfter:           90 * time.Second,
		SettleGrace:          4 * time.Second,
		ClassifierTimeout:    30 * time.Second,
		ParkedAfter:          30 * time.Minute,
	}

	var e Evidence
	working := pty.Observation{Source: pty.SourceProgramStatus, Claim: pty.ProgramWorking}
	if holdsProgramStatus(&e, working, sessionstate.SourceAppServer) {
		t.Fatal("empty evidence claimed to hold working status")
	}
	programStatusEvidence(working, base, sessionstate.SourceAppServer)(&e)

	got := sessionstate.Resolve(e.TerminalEvidence, e.ConversationEvidence, policy, base)
	if got.State != protocol.SessionStateWorking || got.Reason != sessionstate.ReasonProgramWorking {
		t.Fatalf("after execution started: got %s/%s, want working/program_working", got.State, got.Reason)
	}

	if !holdsProgramStatus(&e, working, sessionstate.SourceAppServer) {
		t.Fatal("repeated identical working status should be deduplicated when no newer harness event exists")
	}

	approvalAt := base.Add(time.Second)
	e.LastHarnessEvent = &sessionstate.Observation{
		Source:     sessionstate.SourceHarnessEvent,
		Claim:      sessionstate.ClaimApprovalPending,
		Detail:     "shell rm -rf build",
		ObservedAt: approvalAt,
	}
	got = sessionstate.Resolve(e.TerminalEvidence, e.ConversationEvidence, policy, approvalAt)
	if got.State != protocol.SessionStatePendingApproval || got.Reason != sessionstate.ReasonApprovalOpen {
		t.Fatalf("during approval: got %s/%s, want pending_approval/approval_open", got.State, got.Reason)
	}

	repliedAt := base.Add(2 * time.Second)
	if holdsProgramStatus(&e, working, sessionstate.SourceAppServer) {
		t.Fatal("holdsProgramStatus dropped working status despite a newer pending approval event")
	}
	programStatusEvidence(working, repliedAt, sessionstate.SourceAppServer)(&e)

	got = sessionstate.Resolve(e.TerminalEvidence, e.ConversationEvidence, policy, repliedAt)
	if got.State != protocol.SessionStateWorking || got.Reason != sessionstate.ReasonProgramWorking {
		t.Fatalf("after approval replied: got %s/%s, want working/program_working", got.State, got.Reason)
	}

	if !holdsProgramStatus(&e, working, sessionstate.SourceAppServer) {
		t.Fatal("repeated working status after approval was superseded should deduplicate again")
	}

	failedAt := base.Add(3 * time.Second)
	e.LastHarnessEvent = &sessionstate.Observation{
		Source:     sessionstate.SourceHarnessEvent,
		Claim:      sessionstate.ClaimStopFailed,
		Detail:     "provider.auth: Unauthorized",
		ObservedAt: failedAt,
	}
	idle := pty.Observation{Source: pty.SourceProgramStatus, Claim: pty.ProgramIdle}
	settledAt := base.Add(4 * time.Second)
	programStatusEvidence(idle, settledAt, sessionstate.SourceAppServer)(&e)
	got = sessionstate.Resolve(e.TerminalEvidence, e.ConversationEvidence, policy, settledAt)
	if got.State != protocol.SessionStateWaitingInput || got.Reason != sessionstate.ReasonStopFailed {
		t.Fatalf("after stop failure + settled: got %s/%s, want waiting_input/stop_failed", got.State, got.Reason)
	}
}
