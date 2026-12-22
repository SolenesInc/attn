package daemon_test

import (
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAChatsPushCarriesTheFirstPlainLineOfItsReplyAndTakesAReplyBack(t *testing.T) {
	body := strings.Repeat("Each table was copied and checked.\n\n", 3000)
	for _, agent := range rungAgents() {
		t.Run(string(agent.harness), func(t *testing.T) {
			w, app, cli, pushed := phonePushWorldRunning(t, true, true, pairHybrid, agent.harness)
			session := chatAtRest(t, w, app, agent.harness)
			own, _ := welcomedPhone(t, w, app.SelectedProfile())
			pushOfTurn := func(run func()) testworld.PushNote {
				t.Helper()
				mark := len(app.Log())
				run()
				turnEnded(app, session, mark)
				if _, err := cli.AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionOpen); err != nil {
					t.Fatal(err)
				}
				note := pushed.next()
				settleFromApp(app, testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnByAgent) }))
				pushed.expectClear(app.SelectedProfile(), "s:"+session)
				return note
			}

			note := pushOfTurn(func() {
				agent.says(t, w, app, session, "## The **migration** is [done](https://example.com/run)\n\n"+body+"Shall I drop the old tables?")
			})
			if note.Kind != "waiting" || note.SessionID != session || note.Text != "The migration is done" || !note.ChatReply || !note.InlineReply || note.Truncated {
				t.Fatalf("the push for a long Markdown reply = %+v, want its first plain line and a reply field", note)
			}

			note = pushOfTurn(func() {
				requireSubmitted(t, "the reply", own.submitToChat(session, "reply-1", "say "+strconv.Quote("On it.")))
				if agent.harness == fakeagent.Claude {
					w.HeadlessTask().Answer("On it.")
				}
			})
			if note.Text != "On it." {
				t.Fatalf("the push after the reply = %+v, want the chat's answer to it", note)
			}

			note = pushOfTurn(func() { agent.says(t, w, app, session, strings.Repeat("🔥 every word counts ", 400)) })
			if !strings.HasPrefix(note.Text, "🔥 every word counts") || !strings.HasSuffix(note.Text, "…") || !note.InlineReply || note.Truncated {
				t.Fatalf("the push for a very long first line = %+v, want its start and a reply field", note)
			}
		})
	}
}
