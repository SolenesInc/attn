package daemon_test

import (
	"net/http"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	typeSafeKey     = "typesafe-test-key"
	typeSafeDecider = "brout/typesafe/" + testworld.SystemOneModel
	headlessDecider = "headless/claude-haiku-fake"
)

func typeSafeAt(t *testing.T, w *world, app *testworld.Peer) *testworld.SystemOne {
	t.Helper()
	typesafe := testworld.StartSystemOne(t)
	t.Setenv(config.TypeSafeURLEnv, typesafe.URL)
	setSetting(t, app, "brout.typesafe_key", typeSafeKey)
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
	}{
		{"no connection", func(t *testing.T, w *world, typesafe *testworld.SystemOne) { typesafe.Stop() }, attention.FailureUnavailable, "connection refused"},
		{"a call past the 5 s budget", func(t *testing.T, w *world, typesafe *testworld.SystemOne) { typesafe.Hang() }, attention.FailureUnavailable, "did not answer within 5s"},
		{"a 401", func(t *testing.T, w *world, typesafe *testworld.SystemOne) {
			typesafe.Refuse(http.StatusUnauthorized, "unauthorized", "Invalid API key")
		}, attention.FailureUnavailable, "typesafe/jev-latest answered 401: unauthorized: Invalid API key"},
		{"a 400", func(t *testing.T, w *world, typesafe *testworld.SystemOne) {
			typesafe.Refuse(http.StatusBadRequest, "invalid_request", "criteria too long")
		}, attention.FailureRejected, "typesafe/jev-latest answered 400: invalid_request: criteria too long"},
		{"an answer with no valid choice", func(t *testing.T, w *world, typesafe *testworld.SystemOne) {
			typesafe.Choose(map[string]string{"verdict": "MAYBE"})
		}, attention.FailureUnusableAnswer, `answered verdict "MAYBE"`},
	} {
		t.Run(c.name, func(t *testing.T) {
			w, app, judged, typesafe := typeSafeWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
			c.fail(t, w, typesafe)
			session, agent, settled := settledAgent(t, w, app)
			working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
			runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it.")
			w.awaitTimer(daemon.AttentionStopTimer)
			if c.fallback == attention.FailureUnavailable && strings.Contains(c.reason, "5s") {
				judging := make(chan struct{})
				go func() {
					defer close(judging)
					w.clock.Advance(attentionStopWait)
				}()
				w.awaitTimer(daemon.BroutAttemptTimer)
				w.advance(5 * time.Second)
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

func TestWithNoTypeSafeKeyNoCallReachesTypeSafe(t *testing.T) {
	typesafe := testworld.StartSystemOne(t)
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	t.Setenv(config.TypeSafeURLEnv, typesafe.URL)
	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	if calls := typesafe.Calls(); len(calls) != 0 {
		t.Errorf("with no key, %d calls reached TypeSafe", len(calls))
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

func TestSettingTheTypeSafeKeyProvesItFirst(t *testing.T) {
	typesafe := testworld.StartSystemOne(t)
	w := newWorld(t)
	t.Setenv(config.TypeSafeURLEnv, typesafe.URL)
	app := w.App()

	typesafe.Refuse(http.StatusUnauthorized, "unauthorized", "Invalid API key")
	refused := trySetSetting(app, "brout.typesafe_key", "a-wrong-key")
	if protocol.Deref(refused.Success) || protocol.Deref(refused.Error) != "TypeSafe refused the key: typesafe/jev-latest answered 401: unauthorized: Invalid API key" {
		t.Errorf("setting a key TypeSafe refuses answered success=%v error=%q, want TypeSafe's error", protocol.Deref(refused.Success), protocol.Deref(refused.Error))
	}
	if shown, _ := w.App().Initial.Settings["brout.typesafe_key"].(string); shown != "" {
		t.Errorf("after the refused set, settings show the key as %q, want it empty", shown)
	}

	typesafe.Choose(nil)
	setSetting(t, app, "brout.typesafe_key", typeSafeKey)
	if shown := w.App().Initial.Settings["brout.typesafe_key"]; shown != setting.SecretInDatabase {
		t.Errorf("after TypeSafe answered, settings show the key as %q, want %s", shown, setting.SecretInDatabase)
	}
	calls := typesafe.Calls()
	if len(calls) != 2 || calls[0].Authorization != "Bearer a-wrong-key" || calls[1].Authorization != "Bearer "+typeSafeKey {
		t.Errorf("TypeSafe got %+v, want one test request with each key", calls)
	}

	setSetting(t, app, "brout.typesafe_key", "")
	if calls := typesafe.Calls(); len(calls) != 2 {
		t.Errorf("clearing the key sent %d more requests, want none", len(calls)-2)
	}
}

func TestAKeychainReadThatNeverAnswersHoldsNoCheckpoint(t *testing.T) {
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	keychain := testworld.StartKeychain(t)
	t.Setenv(config.TestKeychainEnv, keychain.URL)
	keychain.NeverAnswerReads()
	typesafe := testworld.StartSystemOne(t)
	t.Setenv(config.TypeSafeURLEnv, typesafe.URL)
	setSetting(t, app, "brout.typesafe_key", typeSafeKey)
	if shown := w.App().Initial.Settings["brout.typesafe_key"]; shown != setting.SecretInKeychain {
		t.Fatalf("settings show the key as %q, want %s", shown, setting.SecretInKeychain)
	}

	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)

	if n := judgedCount(judged); n != 1 {
		t.Errorf("the headless call ran %d times while the keychain read hung, want 1", n)
	}
	if verdict := onlyVerdict(t, w, session); verdict.Decider != headlessDecider {
		t.Errorf("the decision log holds %+v, want the verdict by %s", verdict, headlessDecider)
	}
	if calls := typesafe.Calls(); len(calls) != 1 {
		t.Errorf("TypeSafe got %d requests, want only the key's test request", len(calls))
	}
	if reads := keychain.Reads(); reads != 1 {
		t.Errorf("the keychain got %d reads, want the one still in flight", reads)
	}
}
