package main_test

import (
	"net/http"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

func TestStateExplainNamesTheFallbackWhenTypeSafeRefusedTheLatestVerdict(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	typesafe := testworld.StartSystemOne(t)
	home.Vars = append(home.Vars, "ATTN_HEADLESS_TASKS=on", config.TypeSafeURLEnv+"="+typesafe.URL)
	home.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case strings.Contains(task.Prompt, "Decide whether this agent's turn should open to the user now."):
			task.Answer(`{"verdict":"OPEN","label":"unread report","reason":"the fix landed and only this session reports it"}`)
		case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
			task.Answer(`{"verdict":"DONE"}`)
		default:
			task.Answer("Refund flow")
		}
	})
	home.Start()
	app := home.App()
	requireStdout(t, home.Attn("settings", "set", "queue_mode_enabled", "true"), "true")
	requireStdout(t, home.Attn("settings", "set", "attention_supervisor", "true"), "true")
	if set := home.Run(testworld.Invocation{Args: []string{"settings", "set", "brout.typesafe_key", "-"}, Stdin: "ts-stack-key"}); set.Code != 0 {
		t.Fatalf("setting the TypeSafe key: %+v", set)
	}
	typesafe.Refuse(http.StatusBadRequest, "invalid_request", "criteria too long")

	session := home.Spawn(app, fakeagent.Claude, home.Path("shop"))
	run := home.LaunchedCarrying(app.Terminal(session))
	app.TypeLine(session, "plan the refund flow")
	run.Prompted()
	planning := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	run.Reply("Planned the refund flow. <!-- attn:state=idle -->")
	owed := testworld.AwaitStateAfter(app, planning, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
	})
	app.Send(protocol.SettleTurnMessage{Cmd: protocol.CmdSettleTurn, SessionID: owed.ID})
	settled := testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.StateSince == owed.StateSince && !protocol.Deref(s.TurnOwed)
	})

	sender := home.Spawn(app, fakeagent.Harness("shell"), home.Path("sender"))
	if _, err := home.Client().AgentMsg(session, protocol.SessionID(sender), "the review is in"); err != nil {
		t.Fatal(err)
	}
	home.Advance(sessionmonitor.QuietWindow)
	run.Prompted()
	working := testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	run.Reply("The review found one bug, so I fixed it and landed it. <!-- attn:state=idle -->")
	testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	home.AwaitTimer(daemon.AttentionStopTimer)
	home.FirePending(daemon.AttentionStopTimer)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
	text := home.Attn("state", "explain", session).Stdout
	if !strings.Contains(text, "latest verdict: open (unread report) by headless/claude-haiku-fake") ||
		!strings.Contains(text, "after TypeSafe fell back (rejected): typesafe/jev-latest answered 400: invalid_request: criteria too long") {
		t.Errorf("state explain does not name the fallback:\n%s", text)
	}
	t.Logf("attn state explain:\n%s", text)
}
