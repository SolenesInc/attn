package sessionmonitor

import (
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestSessionInput_PlacementPhaseContracts(t *testing.T) {
	states := []protocol.SessionState{
		protocol.SessionStateLaunching,
		protocol.SessionStateWorking,
		protocol.SessionStatePendingApproval,
		protocol.SessionStateWaitingInput,
		protocol.SessionStateIdle,
		protocol.SessionStateUnknown,
		protocol.SessionStateScheduled,
		protocol.SessionStateRecoverable,
	}
	for _, state := range states {
		t.Run(string(state), func(t *testing.T) {
			promptReady := PhaseAllows(WhenPromptReady, state)
			wantPromptReady := state == protocol.SessionStateIdle || state == protocol.SessionStateWaitingInput || state == protocol.SessionStateUnknown
			if promptReady != wantPromptReady {
				t.Fatalf("WhenPromptReady(%s)=%v, want %v", state, promptReady, wantPromptReady)
			}
			workingOrPromptReady := PhaseAllows(WhenWorkingOrPromptReady, state)
			wantWorkingOrPromptReady := wantPromptReady || state == protocol.SessionStateWorking
			if workingOrPromptReady != wantWorkingOrPromptReady {
				t.Fatalf("WhenWorkingOrPromptReady(%s)=%v, want %v", state, workingOrPromptReady, wantWorkingOrPromptReady)
			}
			turnBoundary := PhaseAllows(AtTurnBoundary, state)
			wantTurnBoundary := state != protocol.SessionStatePendingApproval
			if turnBoundary != wantTurnBoundary {
				t.Fatalf("AtTurnBoundary(%s)=%v, want %v", state, turnBoundary, wantTurnBoundary)
			}
		})
	}
}
