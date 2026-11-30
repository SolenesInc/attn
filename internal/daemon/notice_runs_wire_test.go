package daemon_test

import (
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type noticeRunRecord struct {
	StartedBy        string `json:"started_by"`
	NoticeKind       string `json:"notice_kind"`
	NoticeCheckpoint string `json:"notice_checkpoint"`
	NoticeVerdictAt  string `json:"notice_verdict_at"`
	NoticeAbout      string `json:"notice_about"`
}

type runStream struct {
	t       *testing.T
	secret  []byte
	records []analytics.Record
}

func readRunStream(t *testing.T, w *world, app *testworld.Peer) runStream {
	t.Helper()
	secret, err := hex.DecodeString(strings.TrimSpace(readSecret(t, filepath.Join(w.Dir, "analytics-secret"))))
	if err != nil {
		t.Fatal(err)
	}
	return runStream{t: t, secret: secret, records: streamOutbox(t, app, analytics.StreamRun)}
}

func (s runStream) subject(session string) string {
	return analytics.HashSubject(s.secret, session)
}

func (s runStream) runs(session string) []noticeRunRecord {
	s.t.Helper()
	var runs []noticeRunRecord
	for _, record := range s.records {
		if record.Name != "run" || record.Subject != s.subject(session) {
			continue
		}
		var run noticeRunRecord
		if err := json.Unmarshal(record.Props, &run); err != nil {
			s.t.Fatalf("run record %s: %v", record.Props, err)
		}
		runs = append(runs, run)
	}
	return runs
}

func (s runStream) verdictAt(session, checkpoint string) time.Time {
	s.t.Helper()
	var found []time.Time
	for _, record := range s.records {
		var verdict attentionVerdictRecord
		if record.Name != "attention_verdict" || record.Subject != s.subject(session) {
			continue
		}
		if err := json.Unmarshal(record.Props, &verdict); err != nil {
			s.t.Fatal(err)
		}
		if verdict.Checkpoint == checkpoint {
			found = append(found, record.At)
		}
	}
	if len(found) != 1 {
		s.t.Fatalf("the run stream holds %d attention_verdict records at checkpoint %s for %s, want one", len(found), checkpoint, session)
	}
	return found[0]
}

func (s runStream) oneSupervisorRun(session string) noticeRunRecord {
	s.t.Helper()
	var supervised []noticeRunRecord
	for _, run := range s.runs(session) {
		if run.StartedBy == "supervisor" {
			supervised = append(supervised, run)
		}
	}
	if len(supervised) != 1 {
		s.t.Fatalf("%s has the run records %+v, want one started_by=supervisor", session, s.runs(session))
	}
	return supervised[0]
}

func (s runStream) linksToVerdict(run noticeRunRecord, kind, about, checkpoint string) {
	s.t.Helper()
	verdictAt := s.verdictAt(about, checkpoint)
	linkedAt, err := time.Parse(time.RFC3339Nano, run.NoticeVerdictAt)
	if run.NoticeKind != kind || run.NoticeCheckpoint != checkpoint || err != nil || !linkedAt.Equal(verdictAt) || run.NoticeAbout != s.subject(about) {
		s.t.Errorf("the notice run is %+v, want notice_kind=%s notice_checkpoint=%s notice_verdict_at=%s notice_about=%s",
			run, kind, checkpoint, verdictAt.Format(time.RFC3339Nano), s.subject(about))
	}
}

func TestARunASupervisorNoticeStartsIsMarkedAndLinkedToTheVerdictThatSentIt(t *testing.T) {
	t.Run("a wait check", func(t *testing.T) {
		inBubbleWithAgentsAndVerdicts(t, func(t *testing.T, w *world) {
			agent := waitingOnADeploy(t, w, true, stuckWaitAnswer)
			setAnalyticsEnabled(agent.app, "true")
			w.advance(20 * time.Minute)
			agent.noticeOnly("at 20 minutes", "has run 20 min")
			w.advance(time.Minute)
			agent.answers("The deploy is on step 4 of 6. Keeping the wait.")
			w.advance(attentionFollowUpWindow)

			stream := readRunStream(t, w, agent.app)
			stream.linksToVerdict(stream.oneSupervisorRun(agent.claude.id), "wait_check", agent.claude.id, "elapsed_20m")
		})
	})
	t.Run("a dispatcher's check of its delegate", func(t *testing.T) {
		inBubbleWithAgentsAndVerdicts(t, func(t *testing.T, w *world) {
			d := delegateStopsQuietlyInBubble(t, w)
			setAnalyticsEnabled(d.app, "true")
			d.dispatcher.term.OnSubmit(d.dispatcher.take)
			d.noticesTheDispatcher()
			d.dispatcher.reply("The delegate's migration landed; I will tell the user. <!-- attn:state=idle -->")
			w.advance(attentionFollowUpWindow)

			stream := readRunStream(t, w, d.app)
			stream.linksToVerdict(stream.oneSupervisorRun(d.dispatcher.id), "delegate_check", d.delegate.id, "stop")
		})
	})
	t.Run("a ring that also carries a peer message", func(t *testing.T) {
		inBubbleWithAgentsAndVerdicts(t, func(t *testing.T, w *world) {
			agent := waitingOnADeploy(t, w, true, stuckWaitAnswer)
			setAnalyticsEnabled(agent.app, "true")
			registerSessions(t, w, agent.w.Client(), "reviewer")
			w.advance(19 * time.Minute)
			sendAgentMessage(t, agent.w.Client(), "reviewer", agent.claude.id, "The staging review is in.")
			for range 40 {
				if agent.claude.promptsContaining(inboxDoorbell) > agent.rings {
					agent.answers("Checked the deploy; keeping the wait.")
				}
				w.advance(time.Minute)
			}
			if notices := agent.notices(); len(notices) != 1 {
				t.Fatalf("the agent got the supervisor notices %q, want one", notices)
			}

			runs := readRunStream(t, w, agent.app).runs(agent.claude.id)
			if len(runs) == 0 || runs[0].StartedBy != "ring" || runs[0].NoticeKind != "" || runs[0].NoticeVerdictAt != "" || runs[0].NoticeAbout != "" {
				t.Errorf("the last run is %+v, want the run of the ring carrying the notice and the unread peer message: started_by=ring with no notice link (all runs, newest first: %+v)", runs, runs)
			}
			for _, run := range runs {
				if run.StartedBy == "supervisor" {
					t.Errorf("a ring carrying a peer message started a supervisor run: %+v", runs)
				}
			}
		})
	})
}

func TestANoticeRunTheAgentEndsByClosingItselfIsKeptOnce(t *testing.T) {
	inBubbleWithAgentsAndVerdicts(t, func(t *testing.T, w *world) {
		agent := waitingOnADeploy(t, w, true, stuckWaitAnswer)
		setAnalyticsEnabled(agent.app, "true")
		w.advance(20 * time.Minute)
		agent.noticeOnly("at 20 minutes", "has run 20 min")
		synctest.Wait()
		if state := agent.session().State; state != protocol.SessionStateWorking {
			t.Fatalf("the notice left the agent %s, want it working", state)
		}
		if _, err := w.Client().AgentClose(agent.claude.id, protocol.SessionID(agent.claude.id), "The deploy is fine; nothing is left."); err != nil {
			t.Fatalf("self-close: %v", err)
		}
		synctest.Wait()

		stream := readRunStream(t, w, agent.app)
		stream.linksToVerdict(stream.oneSupervisorRun(agent.claude.id), "wait_check", agent.claude.id, "elapsed_20m")
		if kept := noticeRunSessions(t, w); len(kept) != 1 || kept[0] != agent.claude.id {
			t.Errorf("the notice runs are of the sessions %q, want the closed agent's one run, of %s", kept, agent.claude.id)
		}
	})
}

func noticeRunSessions(t *testing.T, w *world) []string {
	t.Helper()
	db, err := sql.Open("sqlite3", "file:"+filepath.Join(w.Dir, "attn.db")+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	rows, err := db.Query(`SELECT session_id FROM notice_runs`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var sessions []string
	for rows.Next() {
		var session string
		if err := rows.Scan(&session); err != nil {
			t.Fatal(err)
		}
		sessions = append(sessions, session)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return sessions
}
