package daemon_test

import (
	"bytes"
	"database/sql"
	"encoding/json"
	"fmt"
	"io/fs"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	typeSafeKey     = "typesafe-test-key"
	typeSafeDecider = "brout/typesafe/" + testworld.SystemOneModel
	headlessDecider = "headless/claude-haiku-fake"
)

func tryApplyBrout(app *testworld.Peer, format protocol.BroutFormat, document string) protocol.BroutResultMessage {
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.BroutApplyMessage{Cmd: protocol.CmdBroutApply, RequestID: protocol.Ptr(requestID), Document: document, Format: format},
		protocol.EventBroutResult, func(m protocol.BroutResultMessage) bool { return m.RequestID == requestID })
}

func applyBrout(t *testing.T, app *testworld.Peer, document string) *protocol.BroutDocument {
	t.Helper()
	answer := tryApplyBrout(app, protocol.BroutFormatToml, document)
	if !answer.Success || answer.Apply == nil {
		t.Fatalf("brout_apply of\n%s\nanswered %+v, error %q", document, answer, protocol.Deref(answer.Error))
	}
	return answer.Apply
}

func testBrout(t *testing.T, app *testworld.Peer, model string) protocol.BroutTestResult {
	t.Helper()
	requestID := uuid.NewString()
	answer := testworld.Request(app, protocol.BroutTestMessage{Cmd: protocol.CmdBroutTest, RequestID: protocol.Ptr(requestID), Model: model},
		protocol.EventBroutResult, func(m protocol.BroutResultMessage) bool { return m.RequestID == requestID })
	if !answer.Success || answer.Test == nil {
		t.Fatalf("brout_test %s answered %+v, error %q", model, answer, protocol.Deref(answer.Error))
	}
	return *answer.Test
}

func typeSafeConfig(url, key string) string {
	return fmt.Sprintf("routing = [\"typesafe/jev-latest\"]\n\n[providers.typesafe]\nbase_url = %q\napi_key = %q\n", url, key)
}

func typeSafeAt(t *testing.T, w *world, app *testworld.Peer) *testworld.SystemOne {
	t.Helper()
	typesafe := testworld.StartSystemOne(t)
	applyBrout(t, app, typeSafeConfig(typesafe.URL, typeSafeKey))
	w.awaitJobsSettled()
	return typesafe
}

func typeSafeWorld(t *testing.T, headless func(*fakeagent.HeadlessTask)) (*world, *testworld.Peer, chan string, *testworld.SystemOne) {
	t.Helper()
	w, app, judged := supervisorWorld(t, headless)
	return w, app, judged, typeSafeAt(t, w, app)
}

func onlyVerdict(t *testing.T, w *world, session string) attention.LogEntry {
	t.Helper()
	logged := decisionLog(t, w, session)
	if len(logged) != 1 {
		t.Fatalf("the decision log holds %+v, want one verdict", logged)
	}
	return logged[0]
}

func judgedByTypeSafe(t *testing.T, typesafe *testworld.SystemOne, lastMessage string) testworld.SystemOneCall {
	t.Helper()
	calls := typesafe.Calls()
	if len(calls) == 0 {
		t.Fatal("no call reached TypeSafe")
	}
	call := calls[len(calls)-1]
	if call.Authorization != "Bearer "+typeSafeKey || !strings.Contains(string(call.Request.State), lastMessage) ||
		!strings.Contains(string(call.Request.State), `"checkpoint":"stop"`) {
		t.Errorf("TypeSafe got %q with the state %s, want the key and the facts with the last message %q", call.Authorization, call.Request.State, lastMessage)
	}
	return call
}

func TestTypeSafeDecidesAnUnsurePointBeforeTheHeadlessCall(t *testing.T) {
	w, app, judged, typesafe := typeSafeWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	typesafe.Choose(map[string]string{"verdict": "OPEN", "label": "stuck wait"})
	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)

	call := judgedByTypeSafe(t, typesafe, "I fixed it and landed it.")
	var questions []string
	for name, q := range call.Request.Questions {
		for _, option := range q.Choices {
			questions = append(questions, name+"/"+option.Name)
		}
	}
	slices.Sort(questions)
	if want := []string{"label/asks you", "label/nothing wakes it", "label/stuck wait", "label/unread report", "verdict/FINISHED", "verdict/OPEN", "verdict/QUIET"}; !slices.Equal(questions, want) {
		t.Errorf("TypeSafe was asked %q, want %q", questions, want)
	}
	if call.Request.Model != "jev-latest" {
		t.Errorf("TypeSafe was asked for model %q, want the routing entry's jev-latest", call.Request.Model)
	}
	if n := judgedCount(judged); n != 0 {
		t.Errorf("the headless call ran %d times after TypeSafe answered", n)
	}
	verdict := onlyVerdict(t, w, session)
	if verdict.Verdict != attention.Open || verdict.Decider != typeSafeDecider || verdict.Label != attention.LabelStuckWait ||
		verdict.Reason != "a wait far past its normal length" || verdict.Fallback != "" || verdict.Probabilities["OPEN"] != 0.9 {
		t.Errorf("the decision log holds %+v, want open (stuck wait) by %s with the label's description as the reason and the verdict's probabilities", verdict, typeSafeDecider)
	}

	w.advance(attentionFollowUpWindow)
	verdicts, _ := runStreamOnceTheDaemonHasStopped(t, w, session)
	if want := []string{"stop open (stuck wait) by " + typeSafeDecider + " failure= follow_up=nothing"}; !slices.Equal(verdicts, want) {
		t.Errorf("attention records %q, want %q", verdicts, want)
	}
}

func TestAFinishedVerdictFromTypeSafeMarksTheAgentAndLeavesItOpen(t *testing.T) {
	w, app, _, typesafe := typeSafeWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	setSetting(t, app, "attention_supervisor", "true")
	typesafe.Choose(map[string]string{"verdict": "FINISHED"})
	cli := w.Client()
	session, agent, settled := settledAgent(t, w, app)
	working, _ := notificationRunStarts(t, app, cli, agent, session, settled, "the review is in")
	runEnds(w, app, agent, working, "The review found nothing to fix.")
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)
	answering := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	if notices := supervisorNotices(t, cli, session); len(notices) != 1 || !strings.Contains(notices[0], finishedNoticeHeader) {
		t.Fatalf("the finished agent got the notices %q, want one finished check", notices)
	}
	runEnds(w, app, agent, answering, "Nothing is left here; the plan is with the user.")
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)

	marked := testworld.AwaitSession(app, session, markedFinished)
	if marked.Attention.Decider != typeSafeDecider || protocol.Deref(marked.Attention.Label) != "finished" || marked.Attention.Reason != "Nothing is left for the agent or the user; it can be closed." {
		t.Errorf("the agent carries %+v, want the finished mark by %s with the verdict's description as the reason", marked.Attention, typeSafeDecider)
	}
	w.advance(time.Hour)
	if closedAt := protocol.Deref(showSession(t, cli, session).ClosedAt); closedAt != "" {
		t.Errorf("a finished verdict from TypeSafe closed the agent at %s", closedAt)
	}
}

func TestATypeSafeFailureFallsBackToTheHeadlessCallAndSaysWhy(t *testing.T) {
	for _, c := range []struct {
		name     string
		fail     func(t *testing.T, w *world, typesafe *testworld.SystemOne)
		fallback attention.Failure
		reason   string
		hangs    bool
	}{
		{"no connection", func(t *testing.T, w *world, typesafe *testworld.SystemOne) { typesafe.Stop() }, attention.FailureUnavailable, "connection refused", false},
		{"a call past the attempt timeout", func(t *testing.T, w *world, typesafe *testworld.SystemOne) { typesafe.Hang() }, attention.FailureUnavailable, "did not answer within 4s", true},
		{"a 401", func(t *testing.T, w *world, typesafe *testworld.SystemOne) {
			typesafe.Refuse(http.StatusUnauthorized, "unauthorized", "Invalid API key")
		}, attention.FailureUnavailable, "typesafe/jev-latest answered 401: unauthorized: Invalid API key", false},
		{"a 400", func(t *testing.T, w *world, typesafe *testworld.SystemOne) {
			typesafe.Refuse(http.StatusBadRequest, "invalid_request", "criteria too long")
		}, attention.FailureRejected, "typesafe/jev-latest answered 400: invalid_request: criteria too long", false},
		{"an answer with no valid choice", func(t *testing.T, w *world, typesafe *testworld.SystemOne) {
			typesafe.Choose(map[string]string{"verdict": "MAYBE"})
		}, attention.FailureUnusableAnswer, `answered verdict "MAYBE"`, false},
	} {
		t.Run(c.name, func(t *testing.T) {
			w, app, judged, typesafe := typeSafeWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
			c.fail(t, w, typesafe)
			session, agent, settled := settledAgent(t, w, app)
			working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
			runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it.")
			w.awaitTimer(daemon.AttentionStopTimer)
			if c.hangs {
				judging := make(chan struct{})
				go func() {
					defer close(judging)
					w.clock.Advance(attentionStopWait)
				}()
				w.awaitTimer(daemon.BroutAttemptTimer)
				w.advance(4 * time.Second)
				<-judging
			} else {
				w.advance(attentionStopWait)
			}

			if n := judgedCount(judged); n != 1 {
				t.Errorf("the headless call ran %d times after TypeSafe failed, want 1", n)
			}
			verdict := onlyVerdict(t, w, session)
			if verdict.Decider != headlessDecider || verdict.Fallback != c.fallback || !strings.Contains(verdict.FallbackReason, c.reason) {
				t.Errorf("the decision log holds %+v, want the verdict by %s with fallback %s because %q", verdict, headlessDecider, c.fallback, c.reason)
			}
			explained, err := w.Client().StateExplain(session)
			if err != nil {
				t.Fatal(err)
			}
			if v := explained.Verdict; v == nil || protocol.Deref(v.Fallback) != string(c.fallback) || !strings.Contains(protocol.Deref(v.FallbackReason), c.reason) {
				t.Errorf("state explain shows the verdict %+v, want fallback %s because %q", v, c.fallback, c.reason)
			}
			w.advance(attentionFollowUpWindow)
			verdicts, _ := runStreamOnceTheDaemonHasStopped(t, w, session)
			if want := []string{"stop open (unread report) by " + headlessDecider + " failure= follow_up=nothing fallback=" + string(c.fallback)}; !slices.Equal(verdicts, want) {
				t.Errorf("attention records %q, want %q", verdicts, want)
			}
		})
	}
}

func TestASecondRoutingModelGetsWhatIsLeftOfTheFiveSecondBudget(t *testing.T) {
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	first, second := testworld.StartSystemOne(t), testworld.StartSystemOne(t)
	first.Hang()
	second.Hang()
	applyBrout(t, app, fmt.Sprintf(`routing = ["first/jev-latest", "second/jev-latest"]

[providers.first]
protocol = "systemone"
base_url = %q
api_key = "first-key"

[providers.second]
protocol = "systemone"
base_url = %q
api_key = "second-key"
`, first.URL, second.URL))
	session, agent, settled := settledAgent(t, w, app)
	working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
	runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it.")
	w.awaitTimer(daemon.AttentionStopTimer)
	judging := make(chan struct{})
	go func() {
		defer close(judging)
		w.clock.Advance(attentionStopWait)
	}()
	w.awaitTimer(daemon.BroutAttemptTimer)
	first.AwaitCall()
	w.advance(4 * time.Second)
	w.awaitTimer(daemon.BroutAttemptTimer)
	second.AwaitCall()
	w.advance(time.Second)
	<-judging

	if len(first.Calls()) != 1 || len(second.Calls()) != 1 {
		t.Errorf("first got %d calls and second %d, want one each", len(first.Calls()), len(second.Calls()))
	}
	if n := judgedCount(judged); n != 1 {
		t.Errorf("the headless call ran %d times, want once after the budget ran out", n)
	}
	verdict := onlyVerdict(t, w, session)
	if verdict.Decider != headlessDecider || verdict.Fallback != attention.FailureUnavailable || !strings.HasSuffix(verdict.FallbackReason, "no routing model answered within 5s") {
		t.Errorf("the decision log holds %+v, want the headless verdict after the 5 s budget", verdict)
	}
}

func TestAnAppliedCustomProviderDecidesTheNextPointWithNoRestart(t *testing.T) {
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	gateway, backup := testworld.StartSystemOne(t), testworld.StartSystemOne(t)
	gateway.Choose(map[string]string{"verdict": "QUIET"})
	backup.Choose(map[string]string{"verdict": "QUIET"})
	stored := applyBrout(t, app, fmt.Sprintf(`routing = ["gateway/jev-latest", "backup/jev-latest"]

[providers.gateway]
protocol = "systemone"
base_url = %q
headers = { "x-api-key" = "gateway-header-secret" }

[providers.backup]
protocol = "systemone"
base_url = %q
api_key = "backup-key-secret"
`, gateway.URL, backup.URL))
	if strings.Contains(stored.Document, "secret") || !strings.Contains(stored.Toml, "x-api-key = true") || !strings.Contains(stored.Toml, "api_key = true") {
		t.Fatalf("brout_apply answered the document %s and the TOML\n%s, want true in place of each secret", stored.Document, stored.Toml)
	}

	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	calls := gateway.Calls()
	if len(calls) != 1 || calls[0].Header.Get("X-Api-Key") != "gateway-header-secret" || calls[0].Authorization != "" {
		t.Fatalf("the gateway provider got %+v, want one call with its header and no key", calls)
	}
	if verdict := onlyVerdict(t, w, session); verdict.Decider != "brout/gateway/"+testworld.SystemOneModel || verdict.Verdict != attention.Quiet {
		t.Errorf("the decision log holds %+v, want quiet by the custom provider", verdict)
	}

	applyBrout(t, app, fmt.Sprintf(`routing = ["backup/jev-latest", "gateway/jev-latest"]

[providers.gateway]
protocol = "systemone"
base_url = %q
headers = { "x-api-key" = true }

[providers.backup]
protocol = "systemone"
base_url = %q
api_key = true
`, gateway.URL, backup.URL))
	next, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	if calls := backup.Calls(); len(calls) != 1 || calls[0].Authorization != "Bearer backup-key-secret" {
		t.Errorf("after the reorder backup got %+v, want one call with the key it kept", calls)
	}
	if len(gateway.Calls()) != 1 {
		t.Errorf("after the reorder the gateway got %d calls, want none more", len(gateway.Calls())-1)
	}
	if verdict := onlyVerdict(t, w, next); verdict.Decider != "brout/backup/"+testworld.SystemOneModel {
		t.Errorf("after the reorder the decision log holds %+v, want the verdict by backup", verdict)
	}
	if n := judgedCount(judged); n != 0 {
		t.Errorf("the headless call ran %d times", n)
	}
}

func TestAKeptSecretStaysWithItsServer(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	typesafe := typeSafeAt(t, w, app)
	for _, c := range []struct{ document, field string }{
		{"routing = [\"typesafe/jev-latest\"]\n\n[providers.typesafe]\nbase_url = \"https://elsewhere.example\"\napi_key = true\n", "providers.typesafe.api_key"},
		{"routing = [\"gatewy/gpt-6-luna\"]\n\n[providers.typesafe]\napi_key = true\n", "providers.typesafe.api_key"},
		{"routing = [\"gatewy/gpt-6-luna\"]\n\n[providers.typesafe]\nbase_url = " + fmt.Sprintf("%q", typesafe.URL) + "\napi_key = true\n", "routing[0]"},
	} {
		refused := tryApplyBrout(app, protocol.BroutFormatToml, c.document)
		if refused.Success || protocol.Deref(refused.Field) != c.field || protocol.Deref(refused.Error) == "" {
			t.Errorf("brout_apply of\n%s\nanswered %+v with error %q, want it refused on %s", c.document, refused, protocol.Deref(refused.Error), c.field)
		}
	}
	if tested := testBrout(t, app, "typesafe/jev-latest"); tested.Status != http.StatusOK {
		t.Errorf("after the refused applies the old document answers %+v, want 200", tested)
	}
	if calls := typesafe.Calls(); len(calls) != 1 || calls[0].Authorization != "Bearer "+typeSafeKey {
		t.Errorf("TypeSafe got %+v, want only the test's call, with the stored key", calls)
	}
}

func TestBroutTestSaysWhetherAModelAnswers(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	typesafe := typeSafeAt(t, w, app)
	if calls := typesafe.Calls(); len(calls) != 0 {
		t.Fatalf("applying the document sent %d requests, want none", len(calls))
	}
	if tested := testBrout(t, app, "typesafe/jev-latest"); tested.Status != http.StatusOK || tested.Error != nil || tested.Model != "typesafe/jev-latest" {
		t.Errorf("brout_test of a model that answers: %+v", tested)
	}
	typesafe.Refuse(http.StatusUnauthorized, "unauthorized", "Invalid API key")
	if tested := testBrout(t, app, "typesafe/jev-latest"); tested.Status != http.StatusUnauthorized || !strings.Contains(protocol.Deref(tested.Error), "Invalid API key") {
		t.Errorf("brout_test of a model that answers 401: %+v", tested)
	}
}

func TestWithAnEmptyRoutingListTheSupervisorAsksTheHeadlessCallAndTheEndpointIsOff(t *testing.T) {
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	typesafe := testworld.StartSystemOne(t)
	applyBrout(t, app, fmt.Sprintf("[providers.typesafe]\nbase_url = %q\napi_key = %q\n", typesafe.URL, typeSafeKey))
	if state := broutState(w); state != "off: no routing entry" {
		t.Errorf("with an empty routing list, brout.state is %q", state)
	}
	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	if calls := typesafe.Calls(); len(calls) != 0 {
		t.Errorf("with no routing entry, %d calls reached TypeSafe", len(calls))
	}
	if n := judgedCount(judged); n != 1 {
		t.Errorf("the headless call ran %d times, want 1", n)
	}
	if verdict := onlyVerdict(t, w, session); verdict.Decider != headlessDecider || verdict.Fallback != "" {
		t.Errorf("the decision log holds %+v, want the headless verdict with no fallback", verdict)
	}
}

func TestWithHeadlessTasksOffTypeSafeStillDecides(t *testing.T) {
	stopsWithHeadlessOff := func(t *testing.T) (*world, string, *testworld.SystemOne) {
		t.Helper()
		w := newWorld(t, fakeagent.Claude)
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			t.Errorf("a headless task ran with headless tasks off: %q", task.Prompt)
		})
		app := w.App()
		setSetting(t, app, "queue_mode_enabled", "true")
		setSetting(t, app, "attention_supervisor", "true")
		setAnalyticsEnabled(app, "true")
		registerSessions(t, w, w.Client(), "reviewer")
		typesafe := typeSafeAt(t, w, app)
		session, agent, working := mailAgentAtWork(w, app, "shop", "plan the refund flow")
		settled := settleFromApp(app, runEnds(w, app, agent, working, "Planned the refund flow. <!-- attn:state=idle -->"))
		working, _ = notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
		runEnds(w, app, agent, working, "Fixed and landed it. <!-- attn:state=idle -->")
		w.awaitTimer(daemon.AttentionStopTimer)
		return w, session, typesafe
	}
	t.Run("TypeSafe answers", func(t *testing.T) {
		w, session, typesafe := stopsWithHeadlessOff(t)
		typesafe.Choose(map[string]string{"verdict": "QUIET"})
		w.advance(attentionStopWait)
		if verdict := onlyVerdict(t, w, session); verdict.Verdict != attention.Quiet || verdict.Decider != typeSafeDecider || verdict.Fallback != "" {
			t.Errorf("the decision log holds %+v, want quiet by %s", verdict, typeSafeDecider)
		}
	})
	t.Run("TypeSafe fails", func(t *testing.T) {
		w, session, typesafe := stopsWithHeadlessOff(t)
		typesafe.Refuse(http.StatusServiceUnavailable, "overloaded", "try later")
		w.advance(attentionStopWait)
		w.advance(attentionFollowUpWindow)
		verdicts, _ := runStreamOnceTheDaemonHasStopped(t, w, session)
		if want := []string{"stop quiet () by none failure=headless_tasks_off follow_up=nothing fallback=unavailable"}; !slices.Equal(verdicts, want) {
			t.Errorf("attention records %q, want %q", verdicts, want)
		}
	})
}

func filesUnder(t *testing.T, dir string, values ...string) []string {
	t.Helper()
	var holding []string
	err := filepath.WalkDir(dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || !entry.Type().IsRegular() {
			return err
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		for _, value := range values {
			if bytes.Contains(data, []byte(value)) {
				rel, _ := filepath.Rel(dir, path)
				holding = append(holding, rel)
				break
			}
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return holding
}

func TestNoSecretOfTheBroutDocumentLeavesTheKeychain(t *testing.T) {
	w, app, _ := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	keychain := testworld.StartKeychain(t)
	t.Setenv(config.TestKeychainEnv, keychain.URL)
	setAnalyticsEnabled(app, "true")
	gateway := testworld.StartSystemOne(t)
	const key, header = "scan-key-5e2b9d7c1a", "scan-header-8f3c6a0e4b"
	applyBrout(t, app, fmt.Sprintf(`routing = ["gateway/jev-latest"]

[providers.gateway]
protocol = "systemone"
base_url = %q
api_key = %q
headers = { "x-team-token" = %q }
`, gateway.URL, key, header))
	if shown := w.App().Initial.Settings[setting.BroutSecrets.Key]; shown != setting.SecretInKeychain {
		t.Fatalf("settings show brout.secrets as %v, want %s", shown, setting.SecretInKeychain)
	}
	refused := tryApplyBrout(app, protocol.BroutFormatToml, fmt.Sprintf("routing = [\"gateway/jev-latest\"]\n\n[providers.gateway]\nprotocol = \"systemone\"\nbase_url = \"https://elsewhere.example\"\napi_key = %q\nheaders = { \"x-team-token\" = true }\n", key))
	if refused.Success {
		t.Fatalf("an apply that moves a kept header to another server succeeded")
	}
	testBrout(t, app, "gateway/jev-latest")
	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	if verdict := onlyVerdict(t, w, session); verdict.Decider != "brout/gateway/"+testworld.SystemOneModel {
		t.Fatalf("the decision log holds %+v, want the verdict by the gateway", verdict)
	}
	for _, call := range gateway.Calls() {
		if call.Authorization != "Bearer "+key || call.Header.Get("X-Team-Token") != header {
			t.Fatalf("the gateway got %+v, want the key and the header on each call", call)
		}
	}
	payload, err := json.Marshal(w.App().Initial.Settings)
	if err != nil {
		t.Fatal(err)
	}
	if bytes.Contains(payload, []byte(key)) || bytes.Contains(payload, []byte(header)) {
		t.Fatalf("the app's settings payload holds a secret: %s", payload)
	}
	w.stop()
	if held := filesUnder(t, w.Dir, key, header); len(held) != 0 {
		t.Errorf("the home holds a brout secret outside the keychain, in %v", held)
	}
	db, err := sql.Open("sqlite3", "file:"+filepath.Join(w.Dir, "attn.db")+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var facts, records int
	if err := db.QueryRow(`SELECT count(*) FROM bus_events WHERE name = 'setting.changed' AND subject = ?`, setting.BroutConfig.Key).Scan(&facts); err != nil || facts == 0 {
		t.Errorf("the bus recorded %d changes of brout.config: %v", facts, err)
	}
	if err := db.QueryRow(`SELECT count(*) FROM analytics_outbox`).Scan(&records); err != nil || records == 0 {
		t.Errorf("analytics recorded %d records: %v", records, err)
	}
}

func TestAKeychainReadThatNeverAnswersHoldsNoCheckpoint(t *testing.T) {
	keychain := testworld.StartKeychain(t)
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	t.Setenv(config.TestKeychainEnv, keychain.URL)
	typesafe := typeSafeAt(t, w, app)
	if shown := w.App().Initial.Settings[setting.BroutSecrets.Key]; shown != setting.SecretInKeychain {
		t.Fatalf("settings show brout.secrets as %v, want %s", shown, setting.SecretInKeychain)
	}
	w.stop()
	keychain.NeverAnswerReads()
	w.start()
	keychain.AwaitReads(t, 1)
	app = w.App()
	registerSessions(t, w, w.Client(), "reviewer")
	if state := broutState(w); state != "off: brout.config is not read yet" {
		t.Errorf("while the keychain read waits, brout.state is %q", state)
	}

	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)

	if n := judgedCount(judged); n != 1 {
		t.Errorf("the headless call ran %d times while the keychain read hung, want 1", n)
	}
	verdict := onlyVerdict(t, w, session)
	if verdict.Decider != headlessDecider || verdict.Fallback != attention.FailureUnavailable || verdict.FallbackReason != "brout.config is not read yet" {
		t.Errorf("the decision log holds %+v, want the verdict by %s with fallback unavailable because brout.config is not read yet", verdict, headlessDecider)
	}
	explained, err := w.Client().StateExplain(session)
	if err != nil {
		t.Fatal(err)
	}
	if v := explained.Verdict; v == nil || protocol.Deref(v.Fallback) != string(attention.FailureUnavailable) || protocol.Deref(v.FallbackReason) != "brout.config is not read yet" {
		t.Errorf("state explain shows %+v, want fallback unavailable because brout.config is not read yet", v)
	}
	if calls := typesafe.Calls(); len(calls) != 0 {
		t.Errorf("TypeSafe got %d requests while the keychain read hung, want none", len(calls))
	}
	if reads := keychain.Reads(); reads != 1 {
		t.Errorf("the keychain got %d reads, want the one still in flight", reads)
	}

	applyBrout(t, app, "routing = []\n")
	if state := broutState(w); state != "off: no routing entry" {
		t.Errorf("clearing brout while a keychain read is hung left brout.state %q, want off: no routing entry", state)
	}
	keychain.AnswerReads()
	w.awaitJobsSettled()
	if state := broutState(w); state != "off: no routing entry" {
		t.Errorf("after the superseded keychain read finished, brout.state became %q, want off: no routing entry", state)
	}

	applyBrout(t, app, typeSafeConfig(typesafe.URL, typeSafeKey))
	beforeRestart := keychain.Reads()
	w.stop()
	keychain.NeverAnswerReads()
	w.start()
	keychain.AwaitReads(t, beforeRestart+1)
	if state := broutState(w); state != "off: brout.config is not read yet" {
		t.Errorf("after restarting with a hung keychain read, brout.state is %q", state)
	}
}

func TestABroutDocumentTheKeychainRefusedToReadIsReadAgainAtTheNextCheckpoint(t *testing.T) {
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	keychain := testworld.StartKeychain(t)
	t.Setenv(config.TestKeychainEnv, keychain.URL)
	typesafe := typeSafeAt(t, w, app)
	w.stop()
	keychain.FailReads("the login keyring is locked")
	w.start()
	w.awaitJobsSettled()
	app = w.App()
	registerSessions(t, w, w.Client(), "reviewer")
	if state := broutState(w); !strings.HasPrefix(state, "off: brout.config: ") || !strings.Contains(state, "the login keyring is locked") {
		t.Fatalf("with the keychain refusing reads, brout.state is %q", state)
	}
	keychain.Restore()

	first, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	verdict := onlyVerdict(t, w, first)
	if verdict.Decider != headlessDecider || judgedCount(judged) != 1 || verdict.Fallback != attention.FailureUnavailable || !strings.Contains(verdict.FallbackReason, "the login keyring is locked") {
		t.Errorf("the point after the failed load holds %+v, want the headless verdict with fallback unavailable naming the locked keyring", verdict)
	}
	explained, err := w.Client().StateExplain(first)
	if err != nil {
		t.Fatal(err)
	}
	if v := explained.Verdict; v == nil || protocol.Deref(v.Fallback) != string(attention.FailureUnavailable) || !strings.Contains(protocol.Deref(v.FallbackReason), "the login keyring is locked") {
		t.Errorf("state explain shows %+v, want fallback unavailable naming the locked keyring", v)
	}
	w.awaitJobsSettled()
	if state := servingBrout(t, w); state == "" {
		t.Fatal("brout's API is not served after the keychain answered")
	}
	next, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	if verdict := onlyVerdict(t, w, next); verdict.Decider != typeSafeDecider {
		t.Errorf("the next point holds %+v, want the verdict by %s once the document loaded", verdict, typeSafeDecider)
	}
	if calls := typesafe.Calls(); len(calls) != 1 || calls[0].Authorization != "Bearer "+typeSafeKey {
		t.Errorf("TypeSafe got %+v, want one call with the key the keychain gave", calls)
	}
}

func TestDaemonStartupQueriesTheKeychainOnce(t *testing.T) {
	keychain := testworld.StartKeychain(t)
	typesafe := testworld.StartSystemOne(t)
	w := newWorld(t)
	t.Setenv(config.TestKeychainEnv, keychain.URL)
	t.Setenv(config.TypeSafeURLEnv, typesafe.URL)
	app := w.App()
	applyBrout(t, app, typeSafeConfig(typesafe.URL, typeSafeKey))
	w.awaitJobsSettled()
	before := keychain.Reads()

	w.restart()
	w.awaitJobsSettled()

	if added := keychain.Reads() - before; added != 1 {
		t.Errorf("daemon startup read the keychain %d times, want 1", added)
	}
	servingBrout(t, w)
}

func TestHomeServesWhileItsLegacyBroutKeyWaitsForTheKeychain(t *testing.T) {
	w := newWorld(t)
	provider := testworld.StartSystemOne(t)
	t.Setenv(config.TypeSafeURLEnv, provider.URL)
	w.stop()
	holdTypeSafeKeyAsAnOlderBuildCould(t, w, nil, typeSafeKey)

	keychain := testworld.StartKeychain(t)
	t.Setenv(config.TestKeychainEnv, keychain.URL)
	writeArrived := keychain.NeverAnswerWrites()
	defer keychain.AnswerWrites()
	started := make(chan struct{})
	go func() {
		defer close(started)
		w.start()
	}()
	select {
	case <-started:
	case <-time.After(fakeagent.HangGuard):
		keychain.AnswerWrites()
		<-started
		t.Fatal("the daemon did not start while the keychain write waited")
	}
	if t.Failed() {
		return
	}
	select {
	case <-writeArrived:
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("the legacy Brout key did not reach the keychain")
	}
	if state := broutState(w); state != "off: brout.config is not read yet" {
		t.Fatalf("waiting for the keychain, brout.state is %q", state)
	}
	app := w.App()
	if doc, present := app.Initial.Settings[setting.BroutConfig.Key]; present && doc != "" {
		t.Fatalf("the app saw a converted document before the keychain accepted it: %v", doc)
	}

	keychain.AnswerWrites()
	w.awaitJobsSettled()
	if stored := broutStored(t, w, keychain); stored.typeSafeKeyRow || stored.secrets != `{"typesafe":{"api_key":"`+typeSafeKey+`"}}` {
		t.Fatal("the legacy key was not moved from the database into the keychain")
	}
	if test := testBrout(t, app, "typesafe/jev-latest"); test.Status != http.StatusOK {
		t.Fatalf("the converted model answered %+v", test)
	}
	if calls := provider.Calls(); len(calls) != 1 || calls[0].Authorization != "Bearer "+typeSafeKey {
		t.Fatalf("the converted model did not use the migrated key")
	}
}

func TestATypeSafeKeyTheKeychainRefusedToReadIsConvertedAtTheNextCheckpoint(t *testing.T) {
	const key = "ts-older-build-6b1f3d9e2c"
	w, _, _ := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	typesafe := testworld.StartSystemOne(t)
	t.Setenv(config.TypeSafeURLEnv, typesafe.URL)
	keychain := testworld.StartKeychain(t)
	t.Setenv(config.TestKeychainEnv, keychain.URL)
	w.stop()
	holdTypeSafeKeyAsAnOlderBuildCould(t, w, keychain, key)
	keychain.FailReads("the login keyring is locked")
	w.start()
	w.awaitJobsSettled()
	app := w.App()
	registerSessions(t, w, w.Client(), "reviewer")
	if state := broutState(w); !strings.HasPrefix(state, "off: "+setting.BroutTypeSafeKey.Key+": ") || !strings.Contains(state, "the login keyring is locked") {
		t.Errorf("with the keychain refusing reads, brout.state is %q", state)
	}
	if !broutStored(t, w, keychain).typeSafeKeyRow {
		t.Fatal("the failed conversion lost brout.typesafe_key")
	}
	keychain.Restore()

	first, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	if verdict := onlyVerdict(t, w, first); verdict.Decider != headlessDecider || verdict.Fallback != attention.FailureUnavailable || !strings.Contains(verdict.FallbackReason, "the login keyring is locked") {
		t.Errorf("the point after the failed conversion holds %+v, want fallback unavailable naming the locked keyring", verdict)
	}
	w.awaitJobsSettled()
	doc := w.App().Initial.Settings[setting.BroutConfig.Key]
	if want := fmt.Sprintf(`{"routing":["typesafe/jev-latest"],"providers":{"typesafe":{"base_url":%q,"api_key":true}}}`, typesafe.URL); doc != want {
		t.Errorf("after the keychain answered brout.config is %v, want %s", doc, want)
	}
	if stored := broutStored(t, w, keychain); stored.typeSafeKeyRow || stored.secrets != `{"typesafe":{"api_key":"`+key+`"}}` {
		t.Errorf("after the keychain answered the home holds %+v", stored)
	}
	servingBrout(t, w)
	next, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	if verdict := onlyVerdict(t, w, next); verdict.Decider != typeSafeDecider {
		t.Errorf("the next point holds %+v, want %s", verdict, typeSafeDecider)
	}
	if calls := typesafe.Calls(); len(calls) != 1 || calls[0].Authorization != "Bearer "+key {
		t.Errorf("TypeSafe got %+v, want one call with the converted key", calls)
	}
}

func TestADocumentTheHomeServesIsKeptWhenTheKeychainRefusesToClearTheOldTypeSafeKey(t *testing.T) {
	const key = "ts-older-build-6b1f3d9e2c"
	w, app, _ := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	keychain := testworld.StartKeychain(t)
	t.Setenv(config.TestKeychainEnv, keychain.URL)
	typesafe := typeSafeAt(t, w, app)
	w.stop()
	holdTypeSafeKeyAsAnOlderBuildCould(t, w, keychain, key)
	keychain.Refuse("the login keychain is locked")
	w.start()
	w.awaitJobsSettled()
	app = w.App()
	registerSessions(t, w, w.Client(), "reviewer")

	servingBrout(t, w)
	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	if verdict := onlyVerdict(t, w, session); verdict.Decider != typeSafeDecider {
		t.Errorf("the point holds %+v, want the verdict by %s", verdict, typeSafeDecider)
	}
	if calls := typesafe.Calls(); len(calls) != 1 || calls[0].Authorization != "Bearer "+typeSafeKey {
		t.Errorf("TypeSafe got %+v, want one call with the document's key", calls)
	}
	if !broutStored(t, w, keychain).typeSafeKeyRow {
		t.Error("the refused clear lost brout.typesafe_key, so the next start cannot retry it")
	}
}

func TestAHomeRefusesBroutSecretsPastOneMacOSKeychainItem(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	typesafe := testworld.StartSystemOne(t)
	document := func(size int) string {
		return typeSafeConfig(typesafe.URL, strings.Repeat("k", size))
	}
	overhead := len(`{"typesafe":{"api_key":""}}`)
	applyBrout(t, app, document(2991-overhead))
	refused := tryApplyBrout(app, protocol.BroutFormatToml, document(2991-overhead+1))
	if refused.Success || !strings.Contains(protocol.Deref(refused.Error), "2992 bytes, past the 2991 bytes one macOS keychain item holds") {
		t.Fatalf("an apply one byte past the limit answered %+v with %q", refused, protocol.Deref(refused.Error))
	}
	if tested := testBrout(t, app, "typesafe/jev-latest"); tested.Status != http.StatusOK {
		t.Errorf("after the refused apply the document at the limit answers %+v", tested)
	}
	if calls := typesafe.Calls(); len(calls) != 1 || calls[0].Authorization != "Bearer "+strings.Repeat("k", 2991-overhead) {
		t.Errorf("TypeSafe got %d calls, want one with the key at the limit", len(calls))
	}
}

func TestSettingsSetRefusesTheBroutDocumentAndItsSecrets(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	for _, key := range []string{setting.BroutConfig.Key, setting.BroutSecrets.Key} {
		refused := trySetSetting(app, key, `{"routing":["typesafe/jev-latest"]}`)
		if protocol.Deref(refused.Success) || protocol.Deref(refused.Error) != "setting "+key+" is set with attn brout apply" {
			t.Errorf("set_setting %s answered success=%v error=%q", key, protocol.Deref(refused.Success), protocol.Deref(refused.Error))
		}
	}
}

func daemonID(t *testing.T, w *world) string {
	t.Helper()
	id, err := os.ReadFile(filepath.Join(w.Dir, enrollment.DaemonIDFileName))
	if err != nil {
		t.Fatal(err)
	}
	return strings.TrimSpace(string(id))
}

func holdTypeSafeKeyAsAnOlderBuildCould(t *testing.T, w *world, keychain *testworld.Keychain, key string) {
	t.Helper()
	db, err := store.OpenDB(filepath.Join(w.Dir, "attn.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	shown := setting.SecretInDatabase
	if keychain != nil {
		keychain.Put("attn", daemonID(t, w)+"/"+setting.BroutTypeSafeKey.Key, key)
		shown = setting.SecretInKeychain
	} else if _, err := db.Exec(`INSERT INTO secrets (key, value) VALUES (?, ?)`, setting.BroutTypeSafeKey.Key, key); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)`, setting.BroutTypeSafeKey.Key, shown); err != nil {
		t.Fatal(err)
	}
}

type broutAtRest struct {
	document, secrets string
	typeSafeKeyRow    bool
}

func broutStored(t *testing.T, w *world, keychain *testworld.Keychain) broutAtRest {
	t.Helper()
	db, err := sql.Open("sqlite3", "file:"+filepath.Join(w.Dir, "attn.db")+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var rest broutAtRest
	_ = db.QueryRow(`SELECT value FROM settings WHERE key = ? AND copied_from = ''`, setting.BroutConfig.Key).Scan(&rest.document)
	var rows int
	_ = db.QueryRow(`SELECT count(*) FROM settings WHERE key = ?`, setting.BroutTypeSafeKey.Key).Scan(&rows)
	_ = db.QueryRow(`SELECT count(*) + ? FROM secrets WHERE key = ?`, rows, setting.BroutTypeSafeKey.Key).Scan(&rows)
	rest.typeSafeKeyRow = rows > 0
	if keychain != nil {
		items := keychain.Items()
		rest.secrets = items["attn/"+daemonID(t, w)+"/"+setting.BroutSecrets.Key]
		if _, held := items["attn/"+daemonID(t, w)+"/"+setting.BroutTypeSafeKey.Key]; held {
			rest.typeSafeKeyRow = true
		}
	} else {
		_ = db.QueryRow(`SELECT value FROM secrets WHERE key = ?`, setting.BroutSecrets.Key).Scan(&rest.secrets)
	}
	return rest
}

func TestAHomeWithATypeSafeKeyStartsOnTheTypesafeProvider(t *testing.T) {
	const key = "ts-older-build-6b1f3d9e2c"
	for _, store := range []string{"keychain", "database"} {
		for _, interrupted := range []bool{false, true} {
			t.Run(fmt.Sprintf("%s store, interrupted %v", store, interrupted), func(t *testing.T) {
				w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
				typesafe := testworld.StartSystemOne(t)
				t.Setenv(config.TypeSafeURLEnv, typesafe.URL)
				var keychain *testworld.Keychain
				if store == "keychain" {
					keychain = testworld.StartKeychain(t)
					t.Setenv(config.TestKeychainEnv, keychain.URL)
				}
				if interrupted {
					applyBrout(t, app, typeSafeConfig(typesafe.URL, key))
				}
				w.stop()
				holdTypeSafeKeyAsAnOlderBuildCould(t, w, keychain, key)
				w.start()
				w.awaitJobsSettled()
				app = w.App()
				registerSessions(t, w, w.Client(), "reviewer")

				doc := w.App().Initial.Settings[setting.BroutConfig.Key]
				if want := fmt.Sprintf(`{"routing":["typesafe/jev-latest"],"providers":{"typesafe":{"base_url":%q,"api_key":true}}}`, typesafe.URL); doc != want {
					t.Errorf("after the start brout.config is %v, want %s", doc, want)
				}
				if value, held := w.App().Initial.Settings[setting.BroutTypeSafeKey.Key]; held {
					t.Errorf("after the start settings still show brout.typesafe_key as %v", value)
				}
				first := broutStored(t, w, keychain)
				if first.typeSafeKeyRow || first.secrets != `{"typesafe":{"api_key":"`+key+`"}}` {
					t.Errorf("after the start the home holds %+v", first)
				}
				session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
				if verdict := onlyVerdict(t, w, session); verdict.Decider != typeSafeDecider || judgedCount(judged) != 0 {
					t.Errorf("the decision log holds %+v, want the verdict by %s", verdict, typeSafeDecider)
				}
				if calls := typesafe.Calls(); len(calls) != 1 || calls[0].Authorization != "Bearer "+key {
					t.Errorf("TypeSafe got %+v, want one call with the converted key", calls)
				}

				w.restart()
				w.awaitJobsSettled()
				if again := broutStored(t, w, keychain); again != first {
					t.Errorf("a second start changed the home's brout from %+v to %+v", first, again)
				}
			})
		}
	}
}
