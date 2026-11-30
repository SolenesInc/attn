package daemon_test

import (
	"encoding/json"
	"fmt"
	"math"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func cliModelCosts(t *testing.T, w *world, days int) protocol.Response {
	t.Helper()
	conn, err := w.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := json.NewEncoder(conn).Encode(protocol.ModelCostsMessage{Cmd: protocol.CmdModelCosts, Days: days}); err != nil {
		t.Fatal(err)
	}
	var response protocol.Response
	if err := json.NewDecoder(conn).Decode(&response); err != nil {
		t.Fatal(err)
	}
	return response
}

func appModelCosts(t *testing.T, app *testworld.Peer, days int) protocol.ModelCosts {
	t.Helper()
	id := fmt.Sprintf("costs-%d-%d", days, app.EventCount())
	answer := testworld.Request(app, protocol.ModelCostsMessage{Cmd: protocol.CmdModelCosts, Days: days, RequestID: protocol.Ptr(id)}, protocol.EventModelCostsResult,
		func(r protocol.ModelCostsResultEvent) bool { return protocol.Deref(r.RequestID) == id })
	if !answer.Success || answer.ModelCosts == nil {
		t.Fatalf("model_costs over %d days from the app: %+v", days, answer)
	}
	return *answer.ModelCosts
}

func costRow(cost protocol.TaskCost) string {
	about := cost.Task
	if cost.Purpose != nil {
		about += " · " + *cost.Purpose
	}
	unpriced := ""
	if cost.HasUnpricedUsage {
		unpriced = "*"
	}
	return fmt.Sprintf("%s: %d calls, %d in, %d out, $%.7f%s", about, cost.Calls, cost.TokensIn, cost.TokensOut, cost.CostUsd, unpriced)
}

func costRows(costs protocol.ModelCosts) []string {
	var rows []string
	for _, cost := range costs.Tasks {
		rows = append(rows, costRow(cost))
	}
	return rows
}

func loggedCostRows(calls []protocol.ModelCall) []string {
	var sums []protocol.TaskCost
	for _, call := range calls {
		at := slices.IndexFunc(sums, func(c protocol.TaskCost) bool {
			return c.Task == call.Task && protocol.Deref(c.Purpose) == protocol.Deref(call.Purpose)
		})
		if at < 0 {
			sums = append(sums, protocol.TaskCost{Task: call.Task, Purpose: call.Purpose})
			at = len(sums) - 1
		}
		sum := &sums[at]
		sum.Calls++
		sum.TokensIn += call.TokensIn
		sum.TokensOut += call.TokensOut
		sum.CostUsd += protocol.Deref(call.CostUsd)
		sum.HasUnpricedUsage = sum.HasUnpricedUsage || call.CostUsd == nil
	}
	var rows []string
	for _, sum := range sums {
		sum.CostUsd = math.Round(sum.CostUsd*1e7) / 1e7
		rows = append(rows, costRow(sum))
	}
	slices.Sort(rows)
	return rows
}

func sortedCostRows(costs protocol.ModelCosts) []string {
	rows := costRows(costs)
	slices.Sort(rows)
	return rows
}

func TestModelCostsSumTheModelCallLogByTaskAndPurposeOverTheDaysAsked(t *testing.T) {
	w := newTitlingWorld(t, fakeagent.Claude)
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) { task.Answer("ok") })
	token := pairSenderInApp(t, w.Client(), w.TrustedApp(), "Lens")
	sendModelCallFor(t, w, token.Token, "claude", "dictation-refine")
	w.advance(48 * time.Hour)
	for _, purpose := range []string{"dictation-refine", "changelog", "dictation-refine"} {
		sendModelCallFor(t, w, token.Token, "claude", purpose)
	}
	app := w.App()

	call := func(n int) string {
		return fmt.Sprintf("%d calls, %d in, %d out, $%.7f", n, n*fakeagent.FakeTokensIn, n*fakeagent.FakeTokensOut, float64(n)*fakeagent.FakeCostUSD)
	}
	lastDay := appModelCosts(t, app, 1)
	if want := []string{"paired-sender · dictation-refine: " + call(2), "paired-sender · changelog: " + call(1)}; !slices.Equal(costRows(lastDay), want) {
		t.Errorf("model_costs over the last day = %q, want the two purposes of that day, costliest first: %q", costRows(lastDay), want)
	}
	lastWeek := appModelCosts(t, app, 7)
	if want := []string{"paired-sender · dictation-refine: " + call(3), "paired-sender · changelog: " + call(1)}; !slices.Equal(costRows(lastWeek), want) {
		t.Errorf("model_costs over the last week = %q, want the call of two days ago counted too: %q", costRows(lastWeek), want)
	}
	week := protocol.ModelCallLogMessage{Cmd: protocol.CmdModelCallLog, WindowMs: protocol.Ptr(int((7 * 24 * time.Hour).Milliseconds()))}
	if logged := loggedCostRows(readModelCallLog(t, w, week)); !slices.Equal(sortedCostRows(lastWeek), logged) {
		t.Errorf("model_costs over the last week = %q, want the sums of the model call log over that week: %q", sortedCostRows(lastWeek), logged)
	}
	if cli := cliModelCosts(t, w, 7); !cli.Ok || cli.ModelCosts == nil || !slices.Equal(costRows(*cli.ModelCosts), costRows(lastWeek)) {
		t.Errorf("model_costs over the CLI's socket = %+v, want the app's answer %q", cli, costRows(lastWeek))
	}

	if lastWeek.NoticeRuns != nil {
		t.Errorf("model_costs while attention_supervisor is off counts notice runs: %+v", *lastWeek.NoticeRuns)
	}
	setSetting(t, app, "attention_supervisor", "true")
	if on := appModelCosts(t, app, 7); on.NoticeRuns == nil || *on.NoticeRuns != (protocol.NoticeRunCost{}) {
		t.Errorf("model_costs while attention_supervisor is on has notice runs %+v, want none counted", on.NoticeRuns)
	}

	for _, days := range []int{0, 31} {
		refused := cliModelCosts(t, w, days)
		if refused.Ok || !strings.Contains(protocol.Deref(refused.Error), "days must be 1 to 30") {
			t.Errorf("model_costs over %d days = %+v, want a refusal naming 1 to 30", days, refused)
		}
	}
}

func TestModelCostsCountTheRunsSupervisorNoticesStartedApartFromItsModelCalls(t *testing.T) {
	inBubbleWithAgentsAndVerdicts(t, func(t *testing.T, w *world) {
		agent := waitingOnADeploy(t, w, true, stuckWaitAnswer)
		w.advance(20 * time.Minute)
		agent.noticeOnly("at 20 minutes", "has run 20 min")
		w.advance(time.Minute)
		agent.answers("The deploy is on step 4 of 6. Keeping the wait.")
		w.advance(attentionFollowUpWindow)

		costs := appModelCosts(t, agent.app, 1)
		if runs := costs.NoticeRuns; runs == nil || runs.Runs != 1 || runs.Agents != 1 {
			t.Errorf("model_costs counts the notice runs %+v, want the one run the notice started, in one agent", runs)
		}
		day := protocol.ModelCallLogMessage{Cmd: protocol.CmdModelCallLog, WindowMs: protocol.Ptr(int((24 * time.Hour).Milliseconds()))}
		if logged := loggedCostRows(readModelCallLog(t, w, day)); !slices.Equal(sortedCostRows(costs), logged) ||
			!slices.ContainsFunc(costs.Tasks, func(c protocol.TaskCost) bool { return c.Task == "attention-supervisor" }) {
			t.Errorf("model_costs' tasks = %q, want the model call log's sums with the supervisor's own calls: %q", sortedCostRows(costs), logged)
		}

		setSetting(t, agent.app, "attention_supervisor", "false")
		if off := appModelCosts(t, agent.app, 1); off.NoticeRuns != nil || len(off.Tasks) != len(costs.Tasks) {
			t.Errorf("model_costs after attention_supervisor went off = %+v, want the same tasks and no notice runs", off)
		}
	})
}
