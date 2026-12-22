package daemon_test

import (
	"math"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

func TestSessionUsageCountsEveryMessageOnceAcrossARestart(t *testing.T) {
	inProcess(t, needsClosedStore)
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cwd := w.Path("shop")
	session := w.Spawn(app, fakeagent.Claude, cwd)
	claude := w.Launched(session)
	app.TypeLine(session, "add a discount field to checkout")
	claude.Prompted()
	research := "Checkout applies tax after discounts."
	claude.Subagent(research)
	draft := "Checking"
	claude.Stream(draft)
	awaitUsageTokens(app, session, claudeTokens(research)+claudeTokens(draft))

	question := "Before or after tax? <!-- attn:state=waiting_input -->"
	claude.Reply(question)
	counted := claudeTokens(research) + claudeTokens(question)
	usage := awaitUsageTokens(app, session, counted)
	if len(usage.Models) != 1 || usage.Models[0].Purpose != "agent" || usage.MeasurementIncomplete != nil {
		t.Errorf("usage = %+v, want one complete agent row", usage)
	}

	w.restart()
	app = w.App()
	if restored := queriedSession(t, w.Client(), session).Usage; restored == nil || restored.TotalTokens != counted {
		t.Fatalf("usage after the restart = %+v, want %d tokens", restored, counted)
	}

	w.Spawn(app, fakeagent.Claude, cwd, func(m *protocol.SpawnSessionMessage) {
		m.ID = protocol.SessionID(session)
		m.ResumeSessionID = protocol.Ptr(session)
	})
	resumed := w.Launched(session)
	app.TypeLine(session, "after tax")
	resumed.Prompted()
	applied := "Applied after tax. <!-- attn:state=idle -->"
	resumed.Reply(applied)
	counted += claudeTokens(applied)
	if usage := awaitUsageTokens(app, session, counted); usage.MeasurementIncomplete != nil {
		t.Errorf("usage after resuming = %+v, want it still complete", usage)
	}
}

func TestSessionUsageStaysFlaggedIncompleteAcrossARestartOnceATranscriptIsLost(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	claude := w.Launched(session)
	app.TypeLine(session, "find the flaky checkout test")
	claude.Prompted()
	research := "The flaky test races the tax lookup."
	found := "It races the tax lookup. <!-- attn:state=idle -->"
	claude.Subagent(research)
	claude.Reply(found)
	awaitUsageTokens(app, session, claudeTokens(research)+claudeTokens(found))

	claude.DeleteSubagentTranscripts()
	app.TypeLine(session, "fix it")
	claude.Prompted()
	claude.Reply("Fixed. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.Usage != nil && protocol.Deref(s.Usage.MeasurementIncomplete)
	})

	w.restart()
	if usage := queriedSession(t, w.Client(), session).Usage; usage == nil || !protocol.Deref(usage.MeasurementIncomplete) {
		t.Fatalf("usage after the restart = %+v, want it still flagged incomplete", usage)
	}
}

func awaitUsageTokens(app *testworld.Peer, session string, tokens int) *protocol.SessionUsage {
	app.T.Helper()
	return testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.Usage != nil && s.Usage.TotalTokens == tokens
	}).Usage
}

func claudeTokens(text string) int {
	return 2 * len(text)
}

func TestCodexFastPricingSurvivesTogglesAndRestart(t *testing.T) {
	inProcess(t, needsClosedStore)
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := w.Spawn(app, fakeagent.Codex, w.Path("shop"))
	codex := w.Launched(session)
	reply := "Ready. <!-- attn:state=idle -->"
	var tokens int
	var want float64
	for _, tier := range []string{"priority", "default", "fast"} {
		codex.CodexSettings("gpt-6.1-sol", tier)
		app.TypeLine(session, "continue")
		codex.Prompted()
		codex.Subagent(reply)
		codex.Reply(reply)
		tokens += 4 * len(reply)
		multiplier := 1.0
		if tier != "default" {
			multiplier = 2
		}
		want += float64(len(reply)) * 24 * multiplier / 1e6
		usage := awaitUsageTokens(app, session, tokens)
		if usage.CostUsd == nil || math.Abs(*usage.CostUsd-want) > 1e-12 || len(usage.Models) != 1 || usage.HasUnpricedUsage {
			t.Fatalf("usage = %+v, want one fully priced row costing %.9f", usage, want)
		}
	}
	w.restart()
	usage := queriedSession(t, w.Client(), session).Usage
	if usage == nil || usage.TotalTokens != tokens || usage.CostUsd == nil || math.Abs(*usage.CostUsd-want) > 1e-12 {
		t.Fatalf("restored usage = %+v, want %d tokens costing %.9f", usage, tokens, want)
	}
}

func TestAWorkingAgentsUsageReachesTheAppAtOnceThenOncePerWindow(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		w.stack.KeepSessionCostWindows()
		app := w.App()
		agent := w.bubbleClaude(t, app, "shop")
		facts := func() int { return producedBy(busStatus(t, app), "session.cost.changed") }
		quiet := facts()

		appendLegacyCostUsage(t, agent.transcript.Path, "call-1", "claude-opus-4-8", 3, 4)
		w.advance(time.Second)
		awaitUsageTokens(app, agent.id, 7)
		if published := facts() - quiet; published != 1 {
			t.Fatalf("the first growth after a quiet spell published %d facts, want 1 at once", published)
		}

		appendLegacyCostUsage(t, agent.transcript.Path, "call-2", "claude-opus-4-8", 5, 6)
		w.advance(time.Second)
		appendLegacyCostUsage(t, agent.transcript.Path, "call-3", "claude-opus-4-8", 1, 2)
		w.advance(time.Second)
		if published := facts() - quiet; published != 1 {
			t.Errorf("growth inside the window published %d facts in all, want it held until the window ends", published)
		}

		w.advance(sessionmonitor.CostFactWindow)
		awaitUsageTokens(app, agent.id, 21)
		if published := facts() - quiet; published != 2 {
			t.Errorf("the window ended with %d facts in all, want one more carrying the held growth", published)
		}

		w.advance(sessionmonitor.CostFactWindow)
		if published := facts() - quiet; published != 2 {
			t.Errorf("a window with no growth published %d facts in all, want none", published)
		}

		subagent := filepath.Join(strings.TrimSuffix(agent.transcript.Path, ".jsonl"), "subagents", "agent-research.jsonl")
		if err := os.MkdirAll(filepath.Dir(subagent), 0o755); err != nil {
			t.Fatal(err)
		}
		appendLegacyCostUsage(t, subagent, "research-1", "claude-opus-4-8", 3, 4)
		appendLegacyCostUsage(t, agent.transcript.Path, "call-4", "claude-opus-4-8", 2, 2)
		w.advance(time.Second)
		awaitUsageTokens(app, agent.id, 32)
		if published := facts() - quiet; published != 3 {
			t.Errorf("growth after a quiet window published %d facts in all, want one more at once", published)
		}

		w.advance(sessionmonitor.CostFactWindow)
		if published := facts() - quiet; published != 3 {
			t.Errorf("the root and its subagent growing in one tick published %d facts in all, want both carried by the one", published)
		}
	})
}
