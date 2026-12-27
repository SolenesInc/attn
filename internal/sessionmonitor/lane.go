package sessionmonitor

import (
	"errors"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionstate"
)

type Placement uint8

const (
	WhenPromptReady Placement = iota
	WhenWorkingOrPromptReady
	AtTurnBoundary
)

var (
	ErrBlockedByApproval = errors.New("session input blocked by pending approval")
	ErrTargetWorking     = errors.New("session input requires a prompt-ready session, got working")
)

var QuietWindow = 30 * time.Second

func PromptReady(state protocol.SessionState, reason string) bool {
	return settledState(state) || state == protocol.SessionStateWorking && reason == string(sessionstate.ReasonBackgroundParked)
}

func allowedForPhase(placement Placement, state protocol.SessionState, reason string) error {
	if state == protocol.SessionStatePendingApproval {
		return ErrBlockedByApproval
	}
	promptReady := PromptReady(state, reason)
	if placement == WhenPromptReady && !promptReady {
		if state == protocol.SessionStateWorking {
			return ErrTargetWorking
		}
		return fmt.Errorf("session input requires a prompt-ready session, got %s", state)
	}
	if placement == WhenWorkingOrPromptReady && !promptReady && state != protocol.SessionStateWorking {
		return fmt.Errorf("session input requires a working or prompt-ready session, got %s", state)
	}
	return nil
}

func PhaseAllows(placement Placement, state protocol.SessionState) bool {
	return allowedForPhase(placement, state, "") == nil
}
