package main_test

import (
	"database/sql"
	"fmt"
	"path/filepath"
	"strings"
	"testing"

	_ "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnOutpostAgentsNoticeRunIsInTheHomesNoticeRunsOnceThoughItsReportArrivesTwice(t *testing.T) {
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	home.Vars = append(home.Vars, "ATTN_HEADLESS_TASKS=on")
	home.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case strings.Contains(task.Prompt, "Decide whether this agent's turn should open to the user now."):
			task.Answer(`{"verdict":"FINISHED","label":"finished","reason":"the fix landed and nothing is left"}`)
		case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
			task.Answer(`{"verdict":"DONE"}`)
		default:
			task.Answer("Refund flow")
		}
	})
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	kept := home.PauseEvery(pausepoint.NoticeRunReportKept)
	home.Start()
	outpost.Start()
	pair.Connect()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	requireStdout(t, home.Attn("settings", "set", "queue_mode_enabled", "true"), "true")
	requireStdout(t, home.Attn("settings", "set", "attention_supervisor", "true"), "true")

	session := home.Spawn(app, fakeagent.Claude, outpost.Path("shop"), func(msg *protocol.SpawnSessionMessage) { msg.Host = &pair.Host })
	run := outpost.LaunchedCarrying(app.Terminal(session))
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
	outpost.Advance(sessionmonitor.QuietWindow)
	run.Prompted()
	working := testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	if _, err := home.Client().AgentInboxBatch(protocol.SessionID(session), 0); err != nil {
		t.Fatal(err)
	}
	run.Reply("The review found one bug, so I fixed it and landed it. <!-- attn:state=idle -->")
	stopped := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	home.AwaitTimer(daemon.AttentionStopTimer)
	home.FirePending(daemon.AttentionStopTimer)
	outpost.Advance(sessionmonitor.QuietWindow)
	run.Prompted()
	answering := testworld.AwaitStateAfter(app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	run.Reply("Nothing is left, so I am closing. <!-- attn:state=idle -->")
	testworld.AwaitStateAfter(app, answering, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	outpost.Advance(sessionmonitor.QuietWindow)

	kept.Await()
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

	db, err := sql.Open("sqlite3", "file:"+filepath.Join(home.Dir, "attn.db")+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	rows, err := db.Query(`SELECT session_id, notice_kind, notice_checkpoint, notice_about, notice_verdict_at != '', duration_ms > 0 FROM notice_runs`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var noticeRuns []string
	for rows.Next() {
		var sessionID, kind, checkpoint, about string
		var verdictAt, lasted bool
		if err := rows.Scan(&sessionID, &kind, &checkpoint, &about, &verdictAt, &lasted); err != nil {
			t.Fatal(err)
		}
		noticeRuns = append(noticeRuns, fmt.Sprintf("%s %s %s about %s, verdict time %t, lasted %t", sessionID, kind, checkpoint, about, verdictAt, lasted))
	}
	want := fmt.Sprintf("%s finished_check stop about %s, verdict time true, lasted true", session, session)
	if len(noticeRuns) != 1 || noticeRuns[0] != want {
		t.Fatalf("the home's notice runs are %q, want the outpost's one run %q", noticeRuns, want)
	}
}
