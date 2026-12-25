package daemon_test

import (
	"errors"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const recoveryIncomplete = "PTY recovery was incomplete"

func TestARestartKeepsAWorkingAgentWhoseTerminalDoesNotAnswer(t *testing.T) {
	for _, tc := range []struct {
		name     string
		alive    bool
		probeErr error
		answers  bool
		says     string
		retries  int
	}{
		{name: "its worker is alive", alive: true, says: "worker liveness signals were still present"},
		{name: "its liveness probe fails", probeErr: errors.New("worker health timed out"), says: "worker liveness checks were inconclusive", retries: 2},
		{name: "it answers before recovery gives up", answers: true, says: recoveryIncomplete, retries: 1},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
				app := w.App()
				agent := w.terminalClaude(t, app, "shop")
				app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(agent.self), Data: "migrate the schema\r"})
				testworld.AwaitSession(app, agent.id, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
				agent.term.Heartbeat("busy", "Claude Code")

				stall := agent.term.Stall(tc.alive, tc.probeErr)
				recovered := w.PassesOf(pausepoint.RecoverableAgentsReviving)
				w.restart()
				awaitPass(t, recovered)
				stall.Await()
				assertStillWorking(t, w, agent.id)
				warnings := w.App().Initial.Warnings
				warns := func(text string) bool {
					return slices.ContainsFunc(warnings, func(x protocol.DaemonWarning) bool { return strings.Contains(x.Message, text) })
				}
				if !warns(tc.says) {
					t.Fatalf("after the restart the app is warned %+v, want %q", warnings, tc.says)
				}
				if tc.retries == 0 && warns(recoveryIncomplete) {
					t.Fatalf("after the restart the app is warned %+v, want no recovery left to retry", warnings)
				}
				for range tc.retries {
					w.awaitArmed(daemon.PTYRecoveryRetryTimer)
					if tc.answers {
						stall.Release()
					}
					w.clock.Fire(daemon.PTYRecoveryRetryTimer)
				}
				if tc.retries > 0 {
					awaitPass(t, recovered)
				}
				assertStillWorking(t, w, agent.id)
			})
		})
	}
}

func TestARestartRemovesASessionWhoseCloseItCutWhenItsTerminalNeverAnswers(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app := w.App()
		agent := w.terminalClaude(t, app, "shop")
		prepared := w.PauseAt(pausepoint.SessionTeardownPrepared)
		app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(agent.id)})
		prepared.Await()

		agent.term.Stall(false, nil)
		w.stopMidWork()
		w.start()
		w.awaitArmed(daemon.PTYRecoveryRetryTimer)
		app = w.App()
		if !slices.ContainsFunc(app.Initial.Warnings, func(x protocol.DaemonWarning) bool { return strings.Contains(x.Message, recoveryIncomplete) }) {
			t.Fatalf("after the restart the app is warned %+v, want %q", app.Initial.Warnings, recoveryIncomplete)
		}
		w.clock.Fire(daemon.PTYRecoveryRetryTimer)
		w.awaitArmed(daemon.PTYRecoveryRetryTimer)
		w.clock.Fire(daemon.PTYRecoveryRetryTimer)
		testworld.Await(app, protocol.EventSessionsUpdated, func(m protocol.SessionsUpdatedMessage) bool {
			return !slices.ContainsFunc(m.Sessions, func(s protocol.Session) bool { return string(s.ID) == agent.id })
		})
	})
}

func assertStillWorking(t *testing.T, w *world, id string) {
	t.Helper()
	if got := queriedSession(t, w.Client(), id).State; got != protocol.SessionStateWorking {
		t.Fatalf("after the restart the agent is %s, want it still working", got)
	}
}
