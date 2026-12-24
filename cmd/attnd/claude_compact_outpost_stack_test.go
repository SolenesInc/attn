package main_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	outpostCompactRing  = "unread items in your attn inbox"
	outpostCompactReply = "Fixed and closing. <!-- attn:state=idle -->"
)

func (m *outpostMod) closeCompacting(t *testing.T) {
	t.Helper()
	asked := m.outpost.Run(testworld.Invocation{Args: []string{"agent", "close", "--self", "--compact", "-m", compactOutpostReason}, Terminal: string(m.terminal)})
	if asked.Code != 0 {
		t.Fatalf("agent close --self --compact on the outpost exited %d: %s%s", asked.Code, asked.Stdout, asked.Stderr)
	}
	if report := m.run.ModNextCompactReport(); report.Outcome != fakeagent.ModCompactBusy {
		t.Fatalf("the mod reported the compact asked during the turn as %+v, want busy", report)
	}
}

func (m *outpostMod) closeReason(app *testworld.Peer) string {
	closed := testworld.Await(app, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == m.session
	})
	return protocol.Deref(closed.SessionLedgerEntry.CloseReason)
}

const compactOutpostReason = "done with the essay"

func TestAnOutpostSessionWhoseSeedsWaitWasClearedStaysOpenInsteadOfCompacting(t *testing.T) {
	t.Parallel()
	m := newOutpostMod(t)
	m.workingOn(t, m.app, "write the essay")
	var seed protocol.Seed
	m.outpost.Run(testworld.Invocation{Args: []string{"seed", "plant", "Merge the discount field", "--json"}, Terminal: string(m.terminal)}).JSON(t, &seed)
	for _, args := range [][]string{
		{"seed", "tend", seed.ID},
		{"seed", "wait", seed.ID, "-m", "On approval: merge.", "--in", "6h"},
		{"seed", "wait", seed.ID, "--clear"},
	} {
		if done := m.outpost.Run(testworld.Invocation{Args: args, Terminal: string(m.terminal)}); done.Code != 0 {
			t.Fatalf("%v on the outpost exited %d: %s", args, done.Code, done.Stderr)
		}
	}
	m.run.Reply(outpostCompactReply)
	testworld.AwaitSession(m.app, m.session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	m.sendMail(t, m.session, "the review is in")
	if got := m.run.Prompted(); !m.run.ThroughMod || !strings.Contains(got, outpostCompactRing) {
		t.Fatalf("the agent took %q (through the mod: %t), want the ring of the mail", got, m.run.ThroughMod)
	}
	if got := m.run.ModCompactions(); got != 0 {
		t.Errorf("the mod compacted the conversation %d times, want never", got)
	}
}

func TestACompactWhoseTurnEndsWhileTheHomeLinkIsDownWaitsForTheHomeAndThenCloses(t *testing.T) {
	t.Parallel()
	m := newOutpostMod(t)
	m.workingOn(t, m.app, "write the essay")
	m.closeCompacting(t)

	m.pair.Disconnect()
	outpostReachSince(m.app, 0, "outpost", protocol.OutpostReachUnreachable)
	mark := len(m.app.Log())
	m.run.Reply(outpostCompactReply)
	m.outpost.AwaitTimer(daemon.ClaudeModReportRetryTimer)
	if got := m.run.ModCompactions(); got != 0 {
		t.Fatalf("the mod compacted the conversation %d times before the home could check the close", got)
	}

	m.pair.Reconnect()
	defer m.home.FireTimers(bridge.RetryTimer)()
	outpostReachSince(m.app, mark, "outpost", protocol.OutpostReachReachable)
	defer m.outpost.FireTimers(daemon.ClaudeModReportRetryTimer)()
	m.outpost.FirePending(daemon.ClaudeModReportRetryTimer)
	if reason := m.closeReason(m.app); reason != compactOutpostReason {
		t.Fatalf("the session closed for %q, want %q", reason, compactOutpostReason)
	}
}

func TestAnOutpostSessionClosesAfterItsCompactWhenTheHomeRestartsDuringTheCompact(t *testing.T) {
	t.Parallel()
	m := newOutpostMod(t)
	m.workingOn(t, m.app, "write the essay")
	arrived, release := m.run.ModHoldNextCompact()
	m.closeCompacting(t)
	m.run.Reply(outpostCompactReply)
	arrived()

	m.home.Stop()
	release()
	m.outpost.AwaitTimer(daemon.ClaudeModReportRetryTimer)
	m.home.Start()
	app := m.home.App()
	outpostStateOnConnect(app, "outpost", protocol.OutpostStateConnected)
	defer m.outpost.FireTimers(daemon.ClaudeModReportRetryTimer)()
	m.outpost.FirePending(daemon.ClaudeModReportRetryTimer)
	if reason := m.closeReason(app); reason != compactOutpostReason {
		t.Fatalf("the session closed for %q, want %q", reason, compactOutpostReason)
	}
}

func TestAnOutpostSessionStaysOpenAndTakesMailWhenTheOutpostRestartsDuringItsCompact(t *testing.T) {
	t.Parallel()
	m := newOutpostMod(t)
	m.workingOn(t, m.app, "write the essay")
	arrived, release := m.run.ModHoldNextCompact()
	m.closeCompacting(t)
	m.run.Reply(outpostCompactReply)
	arrived()

	m.outpost.Stop()
	m.outpost.Start()
	defer m.home.FireTimers(bridge.RetryTimer)()
	outpostStateOnConnect(m.app, "outpost", protocol.OutpostStateConnected)
	m.outpost.AwaitTimer(claudemod.PollHoldTimer)
	release()
	report := m.run.ModNextCompactReport()
	for report.Outcome == fakeagent.ModCompactBusy {
		report = m.run.ModNextCompactReport()
	}
	if report.Outcome != fakeagent.ModCompactCompacted {
		t.Fatalf("the mod reported the compact as %+v, want compacted", report)
	}

	m.sendMail(t, m.session, "the review is in")
	if got := m.run.Prompted(); !m.run.ThroughMod || !strings.Contains(got, outpostCompactRing) {
		t.Fatalf("the agent took %q (through the mod: %t), want the ring of the mail", got, m.run.ThroughMod)
	}
}

func TestAnOutpostSessionClosesWhenItsCompactNeverReportsAnOutcome(t *testing.T) {
	t.Parallel()
	m := newOutpostMod(t)
	m.workingOn(t, m.app, "write the essay")
	arrived, _ := m.run.ModHoldNextCompact()
	m.closeCompacting(t)
	m.run.Reply(outpostCompactReply)
	arrived()

	defer m.outpost.FireTimers(daemon.CompactOutcomeTripwireTimer)()
	reason := m.closeReason(m.app)
	if !strings.HasPrefix(reason, compactOutpostReason) || !strings.Contains(reason, "compact_outcome_tripwire=") {
		t.Fatalf("the session closed for %q, want the tripwire named", reason)
	}
	m.run.AwaitGone()
}
