package daemon_test

import (
	"encoding/hex"
	"encoding/json"
	"fmt"
	"maps"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func modelCallLog(t *testing.T, w *world, task string) []protocol.ModelCall {
	t.Helper()
	return readModelCallLog(t, w, protocol.ModelCallLogMessage{Cmd: protocol.CmdModelCallLog, Task: protocol.Ptr(task)})
}

func readModelCallLog(t *testing.T, w *world, msg protocol.ModelCallLogMessage) []protocol.ModelCall {
	t.Helper()
	conn, err := w.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := json.NewEncoder(conn).Encode(msg); err != nil {
		t.Fatal(err)
	}
	var response protocol.Response
	if err := json.NewDecoder(conn).Decode(&response); err != nil {
		t.Fatal(err)
	}
	if !response.Ok {
		t.Fatalf("model_call_log: %+v", response)
	}
	return response.ModelCalls
}

func paidCall(call protocol.ModelCall) string {
	cost := "none"
	if call.CostUsd != nil {
		cost = fmt.Sprintf("%.7f", *call.CostUsd)
	}
	about := "nothing"
	if call.SessionID != nil {
		about = "the session"
	}
	return fmt.Sprintf("%s about %s by %s/%s: %d in, %d out, $%s %s, %s", call.Task, about, call.Harness, call.Model, call.TokensIn, call.TokensOut, cost, call.UsdSource, call.Outcome)
}

func sendModelCall(t *testing.T, w *world, token, harness string) *protocol.SenderModelCallResult {
	t.Helper()
	return sendModelCallFor(t, w, token, harness, "dictation-refine")
}

func sendModelCallFor(t *testing.T, w *world, token, harness, purpose string) *protocol.SenderModelCallResult {
	t.Helper()
	conn, err := w.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	msg := protocol.SenderModelCallMessage{
		Cmd: protocol.CmdSenderModelCall, Harness: protocol.Ptr(harness), Input: "hello", LimitMs: int(fakeagent.HangGuard.Milliseconds()),
		Purpose: purpose, SenderToken: token, System: "Answer briefly.", Tier: protocol.Ptr(protocol.ModelTierLight),
	}
	if err := json.NewEncoder(conn).Encode(msg); err != nil {
		t.Fatal(err)
	}
	var response protocol.Response
	if err := json.NewDecoder(conn).Decode(&response); err != nil {
		t.Fatal(err)
	}
	if !response.Ok || response.SenderModelCallResult == nil {
		t.Fatalf("paired call: %+v", response)
	}
	return response.SenderModelCallResult
}

type modelCallRecord struct {
	Task      string   `json:"task"`
	Harness   string   `json:"harness"`
	Model     string   `json:"model"`
	TokensIn  int      `json:"tokens_in"`
	TokensOut int      `json:"tokens_out"`
	USD       *float64 `json:"usd"`
	USDSource string   `json:"usd_source"`
	Outcome   string   `json:"outcome"`
	Sender    string   `json:"sender"`
	Purpose   string   `json:"purpose"`
}

func TestEveryModelCallAttnMakesIsInTheModelCallLogOnceWithItsTaskAndCost(t *testing.T) {
	var mu sync.Mutex
	asked := map[string]int{}
	judged := make(chan string, 8)
	w := newTitlingWorld(t, fakeagent.Codex, fakeagent.Claude)
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		kind := "title or activity"
		switch {
		case strings.Contains(task.Prompt, supervisorQuestion):
			kind = "attention-supervisor"
			judged <- task.Prompt
		case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
			kind = "classifier"
		case task.Prompt == "Answer briefly.\n\nhello":
			kind = "paired-sender"
		}
		mu.Lock()
		asked[string(task.Harness)+" "+kind]++
		mu.Unlock()
		switch kind {
		case "attention-supervisor":
			task.Answer(`{"verdict":"QUIET","label":null,"reason":"a watched pull request will wake it"}`)
		case "classifier":
			task.Answer(`{"verdict":"DONE"}`)
		default:
			task.Answer("Refund flow")
		}
	})
	app := w.App()
	setSetting(t, app, "queue_mode_enabled", "true")
	setSetting(t, app, "attention_supervisor", "true")
	setSetting(t, app, "activity.enabled", "true")
	setSetting(t, app, "activity.config", `{"agent":"codex"}`)
	setAnalyticsEnabled(app, "true")
	w.advance(time.Second)
	app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
	registerSessions(t, w, w.Client(), "reviewer")

	session, agent, settled := settledAgentOf(t, w, app, fakeagent.Codex)
	working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
	runEnds(w, app, agent, working, "Pushed the fix; watching the pull request.")
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)
	if n := judgedCount(judged); n != 1 {
		t.Fatalf("the supervisor asked Codex %d times, want 1", n)
	}
	token := pairSenderInApp(t, w.Client(), w.TrustedApp(), "Dictation")
	if answer := sendModelCall(t, w, token.Token, "claude"); protocol.Deref(answer.Text) != "Refund flow" {
		t.Fatalf("the paired sender's call = %+v", answer)
	}

	calls := modelCallLog(t, w, "")
	logged := map[string]int{}
	paid := map[string]string{}
	for _, call := range calls {
		t.Logf("%s", paidCall(call))
		kind := call.Task
		if kind == "session-title" || kind == "session-activity" {
			kind = "title or activity"
		}
		logged[call.Harness+" "+kind]++
		paid[call.Task] = paidCall(call)
		if call.Task != "paired-sender" && string(protocol.Deref(call.SessionID)) != session {
			t.Errorf("a %s call is about session %v, want %s", call.Task, call.SessionID, session)
		}
	}
	mu.Lock()
	if !maps.Equal(logged, asked) {
		t.Errorf("the model call log holds %v, want one row for each call the harnesses answered: %v", logged, asked)
	}
	mu.Unlock()
	codex := fmt.Sprintf("by codex/gpt-6-luna: %d in, %d out, $0.0000181 priced, answered", fakeagent.FakeTokensIn, fakeagent.FakeTokensOut)
	want := map[string]string{
		"classifier":           "classifier about the session " + codex,
		"session-title":        "session-title about the session " + codex,
		"session-activity":     "session-activity about the session " + codex,
		"attention-supervisor": fmt.Sprintf("attention-supervisor about the session by codex/gpt-5.6-terra: %d in, %d out, $0.0003860 priced, answered", fakeagent.FakeTokensIn, fakeagent.FakeTokensOut),
		"paired-sender":        fmt.Sprintf("paired-sender about nothing by claude/claude-haiku-fake: %d in, %d out, $%.7f reported, answered", fakeagent.FakeTokensIn, fakeagent.FakeTokensOut, fakeagent.FakeCostUSD),
	}
	if !maps.Equal(paid, want) {
		t.Errorf("the model call log's calls:\n  %v\nwant:\n  %v", paid, want)
	}
	if only := modelCallLog(t, w, "classifier"); len(only) != logged["codex classifier"] || slices.ContainsFunc(only, func(c protocol.ModelCall) bool { return c.Task != "classifier" }) {
		t.Errorf("the log of classifier calls holds %d calls, want the %d classifier calls only", len(only), logged["codex classifier"])
	}

	w.advance(30 * time.Minute)
	w.restart()
	secret, err := hex.DecodeString(strings.TrimSpace(readSecret(t, filepath.Join(w.Dir, "analytics-secret"))))
	if err != nil {
		t.Fatal(err)
	}
	recorded := 0
	var verdicts []string
	for _, record := range streamOutbox(t, w.App(), analytics.StreamRun) {
		switch record.Name {
		case "model_call":
			recorded++
			var props modelCallRecord
			if err := json.Unmarshal(record.Props, &props); err != nil {
				t.Fatal(err)
			}
			if props.Task == "paired-sender" {
				if props.Sender != analytics.HashSubject(secret, "Dictation") || props.Purpose != analytics.HashSubject(secret, "dictation-refine") || record.Subject != "" {
					t.Errorf("the paired sender's model_call record = %s about %q, want its sender and purpose hashed and no subject", record.Props, record.Subject)
				}
				continue
			}
			if record.Subject != analytics.HashSubject(secret, session) || props.Harness != "codex" || props.USDSource != "priced" || props.USD == nil ||
				props.TokensIn != fakeagent.FakeTokensIn || props.TokensOut != fakeagent.FakeTokensOut || props.Outcome != "answered" {
				t.Errorf("a %s model_call record = %s about %q, want the session's priced Codex call", props.Task, record.Props, record.Subject)
			}
		case "attention_verdict":
			verdicts = append(verdicts, string(record.Props))
		}
	}
	if recorded != len(calls) {
		t.Errorf("the run stream holds %d model_call records, want one for each of the %d calls", recorded, len(calls))
	}
	if len(verdicts) != 1 || !strings.Contains(verdicts[0], fmt.Sprintf(`"tokens_in":%d,"tokens_out":%d,"usd":0.000386,`, fakeagent.FakeTokensIn, fakeagent.FakeTokensOut)) ||
		!strings.Contains(verdicts[0], `"usd_source":"priced"`) {
		t.Errorf("the attention_verdict records = %q, want one with the supervisor call's tokens and priced cost", verdicts)
	}
}

func verdictRecords(t *testing.T, w *world) []string {
	t.Helper()
	w.advance(attentionFollowUpWindow)
	w.restart()
	var verdicts []string
	for _, record := range streamOutbox(t, w.App(), analytics.StreamRun) {
		if record.Name == "attention_verdict" {
			verdicts = append(verdicts, string(record.Props))
		}
	}
	return verdicts
}

func TestATypeSafeCallIsAModelCallAndItsVerdictCarriesWhatItsCallsCost(t *testing.T) {
	t.Run("TypeSafe decides", func(t *testing.T) {
		w, app, _, typesafe := typeSafeWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
		typesafe.Choose(map[string]string{"verdict": "OPEN", "label": "stuck wait"})
		stopsQuietlyAndWaitsForItsVerdict(t, w, app)
		var supervised []string
		for _, call := range modelCallLog(t, w, "attention-supervisor") {
			supervised = append(supervised, paidCall(call))
		}
		if want := []string{"attention-supervisor about the session by brout/typesafe/" + testworld.SystemOneModel + ": 1500 in, 2 out, $none unpriced, answered"}; !slices.Equal(supervised, want) {
			t.Errorf("the supervisor's model calls = %q, want %q", supervised, want)
		}
		if verdicts := verdictRecords(t, w); len(verdicts) != 1 || !strings.Contains(verdicts[0], `"tokens_in":1500,"tokens_out":2,"usd_source":"unpriced"`) {
			t.Errorf("the attention_verdict records = %q, want TypeSafe's tokens with no price", verdicts)
		}
	})
	t.Run("the headless call answers for an unreachable TypeSafe", func(t *testing.T) {
		w, app, _, typesafe := typeSafeWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
		typesafe.Stop()
		stopsQuietlyAndWaitsForItsVerdict(t, w, app)
		var supervised []string
		for _, call := range modelCallLog(t, w, "attention-supervisor") {
			supervised = append(supervised, paidCall(call))
		}
		want := []string{
			fmt.Sprintf("attention-supervisor about the session by claude/claude-sonnet-fake: %d in, %d out, $%.7f reported, answered", fakeagent.FakeTokensIn, fakeagent.FakeTokensOut, fakeagent.FakeCostUSD),
			"attention-supervisor about the session by brout/: 0 in, 0 out, $none unpriced, failed",
		}
		if !slices.Equal(supervised, want) {
			t.Errorf("the supervisor's model calls = %q, want %q", supervised, want)
		}
		if verdicts := verdictRecords(t, w); len(verdicts) != 1 ||
			!strings.Contains(verdicts[0], fmt.Sprintf(`"tokens_in":%d,"tokens_out":%d,"usd":%v,"usd_source":"reported"`, fakeagent.FakeTokensIn, fakeagent.FakeTokensOut, fakeagent.FakeCostUSD)) {
			t.Errorf("the attention_verdict records = %q, want the headless call's reported cost alone", verdicts)
		}
	})
}

func TestTheModelCallLogReadsTheNewestCallsUnlessAskedForAStretch(t *testing.T) {
	w := newTitlingWorld(t, fakeagent.Claude)
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) { task.Answer("ok") })
	token := pairSenderInApp(t, w.Client(), w.TrustedApp(), "Dictation")
	sendModelCall(t, w, token.Token, "claude")
	oldest := modelCallLog(t, w, "")[0].At
	w.advance(2 * time.Hour)
	for range protocol.ModelCallLogNewest {
		sendModelCall(t, w, token.Token, "claude")
	}

	read := func(window time.Duration) []string {
		msg := protocol.ModelCallLogMessage{Cmd: protocol.CmdModelCallLog}
		if window > 0 {
			msg.WindowMs = protocol.Ptr(int(window.Milliseconds()))
		}
		var at []string
		for _, call := range readModelCallLog(t, w, msg) {
			at = append(at, call.At)
		}
		return at
	}
	if newest := read(0); len(newest) != protocol.ModelCallLogNewest || slices.Contains(newest, oldest) {
		t.Fatalf("model_call_log without a window read %d calls (the oldest among them: %t), want the newest %d", len(newest), slices.Contains(newest, oldest), protocol.ModelCallLogNewest)
	}
	if lastHour := read(time.Hour); len(lastHour) != protocol.ModelCallLogNewest || slices.Contains(lastHour, oldest) {
		t.Fatalf("model_call_log over the last hour read %d calls, want the %d made in it", len(lastHour), protocol.ModelCallLogNewest)
	}
	if lastThree := read(3 * time.Hour); len(lastThree) != protocol.ModelCallLogNewest+1 || lastThree[len(lastThree)-1] != oldest {
		t.Fatalf("model_call_log over the last three hours read %d calls, want all %d, the oldest last", len(lastThree), protocol.ModelCallLogNewest+1)
	}
}
