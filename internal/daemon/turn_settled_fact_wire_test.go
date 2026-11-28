package daemon_test

import (
	"cmp"
	"encoding/hex"
	"encoding/json"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

func TestAStateFactThatSettlesATurnSaysWhetherTheUserOrTheAgentSettledIt(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setAnalyticsEnabled(app, "true")
		setSetting(t, app, "asks_enabled", "true")
		setSetting(t, app, "queue_mode_enabled", "true")
		registerSessions(t, w, cli, "reviewer")
		agent := w.bubbleClaude(t, app, "shop")
		session := protocol.SessionID(agent.id)
		owes := func(prompt string) {
			t.Helper()
			w.advance(time.Second)
			app.TypeLine(agent.id, prompt)
			synctest.Wait()
			agent.reply("Done. <!-- attn:state=waiting_input -->")
			if !protocol.Deref(queriedSession(t, cli, agent.id).TurnOwed) {
				t.Fatalf("the run for %q stopped without opening a turn", prompt)
			}
		}

		owes("fix the tax tests")
		app.Send(protocol.SettleTurnMessage{Cmd: protocol.CmdSettleTurn, SessionID: session})
		synctest.Wait()

		owes("run the migration")
		sendAgentMessage(t, cli, "reviewer", agent.id, "the review is in")
		w.advance(sessionmonitor.QuietWindow)
		pasted := agent.term.Pasted()
		if len(pasted) != 1 {
			t.Fatalf("attn pasted %q, want one doorbell", pasted)
		}
		agent.take(pasted[0])
		readInbox(t, cli, agent.id, 0)
		agent.reply("Noted. <!-- attn:state=idle -->")
		w.advance(time.Second)

		if opened, err := cli.AgentTurn(session, protocol.AgentTurnActionOpen); err != nil || opened.Outcome != protocol.AgentTurnOutcomeOpened {
			t.Fatalf("attn turn open = %+v, %v; want opened", opened, err)
		}
		if settled, err := cli.AgentTurn(session, protocol.AgentTurnActionSettle); err != nil || settled.Outcome != protocol.AgentTurnOutcomeSettled {
			t.Fatalf("attn turn settle = %+v, %v; want settled", settled, err)
		}
		synctest.Wait()

		asked, err := cli.AskOpen(session, "", cacheAsk, "", w.Path("shop"))
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		owes("pick a cache store")
		answerAsk(t, app, asked.ID)
		synctest.Wait()
		agent.reply("Postgres it is. <!-- attn:state=waiting_input -->")

		owes("wire the cache")
		snoozeUntil(app, agent.id, time.Now().Add(time.Hour))
		synctest.Wait()

		secret, err := hex.DecodeString(strings.TrimSpace(readSecret(t, filepath.Join(w.Dir, "analytics-secret"))))
		if err != nil {
			t.Fatal(err)
		}
		subject := analytics.HashSubject(secret, agent.id)
		var settles []string
		plain := 0
		records := mirroredRecords(t, app, "session.state.changed")
		slices.SortFunc(records, func(a, b analytics.Record) int { return cmp.Compare(a.Seq, b.Seq) })
		for _, record := range records {
			if record.Subject != subject {
				continue
			}
			var props map[string]json.RawMessage
			if err := json.Unmarshal(record.Props, &props); err != nil {
				t.Fatalf("props %s: %v", record.Props, err)
			}
			settledBy, settled := props["settled_by"]
			delete(props, "settled_by")
			delete(props, "session")
			delete(props, "repo")
			if len(props) != 0 {
				t.Errorf("a state fact carries %s, want at most settled_by beside the derived traits", record.Props)
			}
			if !settled {
				plain++
				continue
			}
			var by string
			if err := json.Unmarshal(settledBy, &by); err != nil {
				t.Fatalf("settled_by %s is not plain text: %v", settledBy, err)
			}
			settles = append(settles, by)
		}
		if want := []string{"user", "attn", "agent", "user", "user"}; !slices.Equal(settles, want) {
			t.Errorf("the state facts that settled a turn say settled_by %v, want %v (app settle, notification run, attn turn settle, ask answer, snooze)", settles, want)
		}
		if plain == 0 {
			t.Error("no state fact without a settle was mirrored, want the runs' state changes with no payload")
		}
	})
}
