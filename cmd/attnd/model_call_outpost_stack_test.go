package main_test

import (
	"encoding/json"
	"fmt"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnOutpostsSessionTitleCallIsInTheHomesModelCallLogOnceThoughItsReportArrivesTwice(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost.Vars = append(outpost.Vars, "ATTN_HEADLESS_TASKS=on")
	titleHeld := make(chan struct{})
	outpost.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		if strings.Contains(task.Prompt, "Classify how this assistant message ends") {
			select {
			case <-titleHeld:
			case <-t.Context().Done():
			}
			task.Answer(`{"verdict":"DONE"}`)
			return
		}
		task.Answer("Refund flow")
	})
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	kept := home.PauseEvery(pausepoint.ModelCallReportKept)
	home.Start()
	outpost.Start()
	pair.Connect()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App

	session := home.Spawn(app, fakeagent.Claude, outpost.Path("shop"), func(msg *protocol.SpawnSessionMessage) { msg.Host = &pair.Host })
	run := outpost.LaunchedCarrying(app.Terminal(session))
	app.TypeLine(session, "plan the refund flow")
	run.Prompted()
	run.Reply("Planned the refund flow. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.Label == "Refund flow" })

	kept.Await()
	close(titleHeld)
	pair.Disconnect()
	outpostReachSince(app, 0, "outpost", protocol.OutpostReachUnreachable)
	mark := len(app.Log())
	kept.Release()
	outpost.AwaitTimer(daemon.ClaudeModReportRetryTimer)
	pair.Reconnect()
	defer home.FireTimers(bridge.RetryTimer)()
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	defer outpost.FireTimers(daemon.ClaudeModReportRetryTimer)()
	outpost.FirePending(daemon.ClaudeModReportRetryTimer)
	kept.Await()
	kept.Release()

	listed := home.Attn("model", "log", "--task", "session-title", "--json")
	var calls []protocol.ModelCall
	if err := json.Unmarshal([]byte(listed.Stdout), &calls); err != nil {
		t.Fatalf("attn model log --json printed %q: %v (stderr %q)", listed.Stdout, err, listed.Stderr)
	}
	want := fmt.Sprintf("session-title for %s by claude/claude-haiku-fake: %d in, %d out, $%.4f reported, answered", session, fakeagent.FakeTokensIn, fakeagent.FakeTokensOut, fakeagent.FakeCostUSD)
	if len(calls) != 1 {
		t.Fatalf("the home's model call log holds %d session title calls, want the outpost's one call: %+v", len(calls), calls)
	}
	call := calls[0]
	got := fmt.Sprintf("%s for %s by %s/%s: %d in, %d out, $%.4f %s, %s", call.Task, protocol.Deref(call.SessionID), call.Harness, call.Model,
		call.TokensIn, call.TokensOut, protocol.Deref(call.CostUsd), call.UsdSource, call.Outcome)
	if got != want {
		t.Errorf("the home's model call log holds %q, want %q", got, want)
	}
}
