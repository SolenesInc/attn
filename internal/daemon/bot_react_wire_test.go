package daemon_test

import (
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func (b *changedBot) reactions() []string {
	b.t.Helper()
	var reactions []string
	for _, row := range readChatRows(b.t, b.app, protocol.ChatRowsMessage{SessionID: b.bot.SessionID}).Rows {
		if row.Tag == "user" {
			reactions = append(reactions, row.React)
		}
	}
	return reactions
}

func (b *changedBot) requireReactions(when string, want ...string) {
	b.t.Helper()
	if got := b.reactions(); !slices.Equal(got, want) {
		b.t.Fatalf("%s the user's messages have the reactions %q, want %q", when, got, want)
	}
}

func (c agentToolsCaller) reacts(t *testing.T, emoji string) {
	t.Helper()
	if got := c.answers(t, "react", map[string]any{"emoji": emoji}); !strings.Contains(got, "reacted") {
		t.Fatalf("react with %q answers %q", emoji, got)
	}
}

func TestAReactionStandsOnTheUsersNewestMessageAndLeavesTheBotReadAndThePhoneSilent(t *testing.T) {
	b, phone := textsBot(t)
	session := string(b.bot.SessionID)
	bot := agentOf(t, b.world, b.bot.SessionID)
	const asked = "Shall I book the plumber?"
	b.inATurn("words-1", func() { bot.says(t, asked) })
	phone.expect("waiting", asked)
	settleFromApp(b.app, testworld.AwaitSession(b.app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) }))

	mark := len(b.app.Log())
	b.inATurn("words-2", func() {
		for _, refused := range []string{"ok", ":+1:", "👍👍", "👍 done"} {
			if got := bot.answers(t, "react", map[string]any{"emoji": refused}); !strings.Contains(got, refused+" is not one emoji") {
				t.Errorf("react with %q answers %q, want a refusal that names it", refused, got)
			}
		}
		b.requireReactions("after the refusals", "", "")
		for _, emoji := range []string{"👍", "❤️", "❤", "🎉", "😂", "🇸🇪"} {
			bot.reacts(t, emoji)
			b.requireReactions("while the run is open", "", emoji)
		}
		bot.reacts(t, "👩🏽‍🔧")
	})
	rested := testworld.AwaitSessionSince(b.app, mark, session, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && !protocol.Deref(s.TurnOwed)
	})
	b.requireReactions("once the run ended", "", "👩🏽‍🔧")
	b.requireTexts("after a turn that only reacted", []string{asked})
	b.awaitLastLine(asked)

	if got := bot.answers(t, "react", map[string]any{"emoji": "👍"}); !strings.Contains(got, "The user wrote no message in this turn.") {
		t.Errorf("react with no turn open answers %q, want a refusal", got)
	}
	b.requireReactions("after a reaction with no turn open", "", "👩🏽‍🔧")

	bot.says(t, "Thursday is booked.")
	phone.expectLoud("waiting", "Thursday is booked.")
	testworld.AwaitStateAfter(b.app, rested, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
}

func TestASnoozedBotsMessageStaysUnreadAfterItsChatWakes(t *testing.T) {
	b, phone := textsBot(t)
	session := b.bot.SessionID
	const said = "Shall I book the plumber?"
	b.inATurn("words-1", func() { agentOf(t, b.world, session).says(t, said) })
	phone.expect("waiting", said)
	if err := b.cli.SnoozeSession("", session, time.Now().Add(time.Hour)); err != nil {
		t.Fatalf("snooze: %v", err)
	}
	phone.expectClear(b.app.SelectedProfile(), "s:"+string(session))
	b.app.Send(protocol.WakeTurnMessage{Cmd: protocol.CmdWakeTurn, SessionID: session})
	phone.expect("waiting", said)

	registerSessions(t, b.world, b.cli, "helper")
	const later = "Ship it?"
	if _, err := b.cli.AskOpen("helper", "", ":::question\n"+later+"\n- [ ] Yes\n- [ ] No\n:::\n", "", b.world.Path("helper")); err != nil {
		t.Fatalf("ask: %v", err)
	}
	phone.expect("ask", later)
}

func TestAReactionToAnAnswerStandsOnTheMessageThatNamesItsQuestion(t *testing.T) {
	b := newChangedBot(t, claudeChatFake())
	setSetting(t, b.app, "asks_enabled", "true")
	bot := agentOf(t, b.world, b.bot.SessionID)
	asked := askFrom(t, b.cli, b.bot.SessionID, "", firstJobAsk, "What first?", b.Path("shop"))

	mark := len(b.app.Log())
	requireAnswered(t, b.app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	task := b.HeadlessTask()
	bot.reacts(t, "👍")
	task.Answer("On it.")
	turnEnded(b.app, string(b.bot.SessionID), mark)
	rows := readChatRows(t, b.app, protocol.ChatRowsMessage{SessionID: b.bot.SessionID}).Rows
	answer := slices.IndexFunc(rows, func(r chatRow) bool { return r.Tag == "user" && r.Ask == asked.ID })
	if answer < 0 || rows[answer].React != "👍" {
		t.Fatalf("the chat's rows are %+v, want a 👍 on the answer to %s", rows, asked.ID)
	}
}

func TestReactIsOfferedOnlyInABotsOwnChatWithTheApprovedHelp(t *testing.T) {
	b := newChangedBot(t, acpChatFake(fakeagent.Codex))
	b.makesRoutine("", "Mail", mailLine)
	runBot[protocol.RoutineRun](t, b.cli, "routine run", command.RoutineRunArgs{Bot: b.bot.ID, Routine: "Mail"})
	routine := runBot[protocol.Routine](t, b.cli, "routine show", command.RoutineShowArgs{Bot: b.bot.ID, Routine: "Mail"})
	plain := protocol.SessionID(acpChat(t, b.world, b.app, fakeagent.Codex, ""))

	help, offered := agentOf(t, b.world, b.bot.SessionID).offered(t)["react"]
	if !offered || !strings.HasPrefix(help, "React to the user's newest message, or to the card they just answered, with one emoji.") {
		t.Errorf("a bot's own chat is offered react: %v, with the help %q", offered, help)
	}
	for name, session := range map[string]protocol.SessionID{"a routine's run": protocol.Deref(routine.Session), "a normal agent": plain} {
		agent := agentOf(t, b.world, session)
		if _, offered := agent.offered(t)["react"]; offered {
			t.Errorf("%s is offered react", name)
		}
		args := map[string]any{"emoji": "👍"}
		if got, unknown := agent.answers(t, "react", args), agent.answers(t, "nosuch", args); got != strings.ReplaceAll(unknown, "nosuch", "react") {
			t.Errorf("react answers %s %q, want what an unknown tool gets, %q", name, got, unknown)
		}
	}
}
