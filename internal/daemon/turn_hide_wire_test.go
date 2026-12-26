package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	reportElsewhere = "`routine_report` works only in a routine's run."
	hideElsewhere   = "`turn_hide()` works only in a bot chat, in a turn that a note from attn started. A routine's run stays silent by ending without `routine_report`."
	hideFromTheUser = "The user wrote in this turn. Answer them."
)

// refusal is what the agent of the chat reads when its script makes the call.
func (r *routineWorld) refusal(chat protocol.SessionID, call string) string {
	r.t.Helper()
	agent := agentToolsCaller{w: r.world, bearer: agentCredential(r.t, r.world, "c."+string(chat))}
	text, failed := agent.script(r.t, "attn_record", "try { "+call+"; return 'not refused' } catch (e) { return e.message }")
	if failed {
		r.t.Fatalf("a script that calls %s fails with %q", call, text)
	}
	said, _ := scriptAnswer(r.t, text)
	return said
}

func (r *routineWorld) hides(session protocol.SessionID) error {
	var out protocol.AgentTurnResult
	return r.cli.RunCommand("turn hide", session, struct{}{}, &out)
}

func (r *routineWorld) lastLine() string {
	r.t.Helper()
	return protocol.Deref(runBot[protocol.BotListResult](r.t, r.cli, "bot ls", command.BotLsArgs{}).Bots[0].LastLine)
}

func TestABotsWordsInATurnThatANoteStartedShowOnceTheTurnIsDoneUnlessItHidesThem(t *testing.T) {
	r := newRoutineWorld(t)
	setSetting(t, r.app, botChatShows, "all")
	registerSessions(t, r.world, r.cli, "lead")
	session := string(r.bot.SessionID)
	r.talk("hello", "Hi.")
	screen := watchChat(t, r.app, session, "screen-1", nil)
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	before := cardTexts(screen.rows)
	mark := 0
	rung := func(news string) *fakeagent.HeadlessTask {
		t.Helper()
		mark = len(r.app.Log())
		sendAgentMessage(t, r.cli, "lead", session, news)
		r.HeadlessTask().AskToUse(fakeagent.ToolAsk{Name: "Read", Input: map[string]any{"file_path": "rent.md"}, Says: "Reading what " + news})
		task := r.HeadlessTask()
		working := screen.awaitState(statusIs(protocol.ChatStatusWorking))
		if protocol.Deref(working.Silent) || working.StopTarget == nil {
			t.Fatalf("while the bot works on a note its chat's state is %+v, want one that shows it work", working)
		}
		if got := cardTexts(screen.rows); !slices.Equal(got, before) {
			t.Fatalf("while the bot works on a note its chat shows %q, want only %q", got, before)
		}
		if got := cardTexts(r.rows(r.bot.SessionID)); !slices.Equal(got, before) {
			t.Fatalf("while the bot works on a note a page of its chat holds %q, want only %q", got, before)
		}
		return task
	}

	hidden := rung("the build is green")
	if _, err := placeCard(r.cli, session, "bots/run", "{}", "The build"); err != nil {
		t.Fatalf("chat place: %v", err)
	}
	screen.awaitRow(func(row chatRow) bool { return row.Tag == "card" })
	for range 2 {
		if err := r.hides(r.bot.SessionID); err != nil {
			t.Fatalf("hide the turn: %v", err)
		}
	}
	hidden.Answer("Nothing for you.")
	turnEnded(r.app, session, mark)
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	before = append(before, "card: The build")
	for name, got := range map[string][]string{
		"screen": cardTexts(screen.rows), "page": cardTexts(r.rows(r.bot.SessionID)), "screen opened afterwards": cardTexts(watchChat(t, r.app, session, "screen-2", nil).opened()),
	} {
		if !slices.Equal(got, before) {
			t.Errorf("after the hidden turn the %s shows %q, want only %q", name, got, before)
		}
	}
	if line := r.lastLine(); line != "Hi." {
		t.Errorf("after the hidden turn the bot's row reads %q, want what it said before", line)
	}
	readInbox(t, r.cli, session, 0)

	told := rung("the build is red")
	told.Answer("The build is red.")
	turnEnded(r.app, session, mark)
	screen.awaitRow(func(row chatRow) bool { return row.Tag == "assistant" && row.Text == "The build is red." })

	if talk := r.givenTalk(r.rentOnce()); !strings.Contains(talk, "The build is red.") || strings.Contains(talk, "Nothing for you.") {
		t.Errorf("a run reads this of the chat with the user: %q, want what the bot told and not what it hid", talk)
	}
}

func TestACallThatWaitsShowsInATurnTheBotHides(t *testing.T) {
	r := newRoutineWorld(t)
	setSetting(t, r.app, botChatShows, "all")
	registerSessions(t, r.world, r.cli, "lead")
	session := string(r.bot.SessionID)
	requireTalked(t, "ask before each call", talkToChat(r.app, "mode-1", protocol.ChatPermissionModeMessage{Cmd: protocol.CmdChatPermissionMode, RequestID: "mode-1", SessionID: r.bot.SessionID, Mode: protocol.ChatPermissionModeAcceptEdits}))
	screen := watchChat(t, r.app, session, "screen-1", nil)
	sendAgentMessage(t, r.cli, "lead", session, "the build is red")
	task := r.HeadlessTask()
	if err := r.hides(r.bot.SessionID); err != nil {
		t.Fatalf("hide the turn: %v", err)
	}
	task.AskToUse(fakeagent.ToolAsk{Name: "Bash", Input: map[string]any{"command": "rm -rf build"}, Says: "Clearing the build."})
	waiting := screen.awaitRow(func(row chatRow) bool {
		return row.Tag == "call" && row.Approval != nil && row.Approval.State == "waiting"
	})
	if slices.ContainsFunc(screen.rows, func(row chatRow) bool { return row.Tag == "assistant" }) {
		t.Fatalf("beside the call that waits the hidden turn shows %q, want the call alone", cardTexts(screen.rows))
	}
	mark := len(r.app.Log())
	if result := approve(t, r.app, session, waiting.ID, "approve-1", "now", ""); !result.Success {
		t.Fatalf("approve: %s", protocol.Deref(result.Error))
	}
	r.HeadlessTask().Answer("Cleared.")
	turnEnded(r.app, session, mark)
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	if slices.ContainsFunc(screen.rows, func(row chatRow) bool { return row.Tag == "assistant" }) {
		t.Fatalf("after the hidden turn the chat shows %q, want none of the bot's words", cardTexts(screen.rows))
	}
}

func TestABotHidesOnlyATurnThatANoteStartedAndThatTheUserDidNotWriteIn(t *testing.T) {
	r := newRoutineWorld(t)
	setSetting(t, r.app, botChatShows, "all")
	registerSessions(t, r.world, r.cli, "lead")
	refused := func(who string, session protocol.SessionID, why string) {
		t.Helper()
		if read := r.refusal(session, "turn_hide()"); read != why {
			t.Errorf("turn_hide from %s answers %q, want %q", who, read, why)
		}
	}
	refused("the resting bot", r.bot.SessionID, hideElsewhere)

	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	run := r.HeadlessTask()
	refused("a routine's run", r.chatOf(rent.ID), hideElsewhere)
	run.Answer("")

	plain := chatAtRest(t, r.world, r.app, fakeagent.Claude)
	sendAgentMessage(t, r.cli, "lead", plain, "the build is red")
	other := r.HeadlessTask()
	refused("an ordinary chat that attn rang", protocol.SessionID(plain), hideElsewhere)
	other.Answer("Seen.")

	screen := watchChat(t, r.app, string(r.bot.SessionID), "screen-1", nil)
	mark := len(r.app.Log())
	r.say(r.bot.SessionID, "how is the rent?")
	asked := r.HeadlessTask()
	refused("the bot in a turn the user started", r.bot.SessionID, hideFromTheUser)
	asked.Answer("Paid.")
	screen.awaitRow(func(row chatRow) bool { return row.Tag == "assistant" && row.Text == "Paid." })
	turnEnded(r.app, string(r.bot.SessionID), mark)

	mark = len(r.app.Log())
	sendAgentMessage(t, r.cli, "lead", string(r.bot.SessionID), "the build is red")
	noted := r.HeadlessTask()
	if err := r.hides(r.bot.SessionID); err != nil {
		t.Fatalf("hide the turn: %v", err)
	}
	r.say(r.bot.SessionID, "is the build red?")
	if words := r.AwaitClaudeWaiting(); words != "is the build red?" {
		t.Fatalf("the working bot reads %q, want the user's words", words)
	}
	noted.Answer("Looking at the build.")
	joined := r.HeadlessTask()
	screen.awaitRow(func(row chatRow) bool { return row.Tag == "user" && row.Text == "is the build red?" })
	refused("the bot in a turn the user wrote in", r.bot.SessionID, hideFromTheUser)
	joined.Answer("Yes, it is red.")
	turnEnded(r.app, string(r.bot.SessionID), mark)
	for _, words := range []string{"Looking at the build.", "Yes, it is red."} {
		screen.awaitRow(func(row chatRow) bool { return row.Tag == "assistant" && row.Text == words })
	}
}

func TestAHiddenTurnRingsNoPhoneAndATurnThatTellsRingsItOnce(t *testing.T) {
	r, phone := askingBot(t)
	mark := len(r.app.Log())
	sendAgentMessage(t, r.cli, "reviewer", string(r.bot.SessionID), "the build is green")
	hidden := r.HeadlessTask()
	if err := r.hides(r.bot.SessionID); err != nil {
		t.Fatalf("hide the turn: %v", err)
	}
	hidden.Answer("Nothing for you.")
	if rested := turnEnded(r.app, string(r.bot.SessionID), mark); protocol.Deref(rested.TurnOwed) {
		t.Error("a turn that the bot hid left its chat unread")
	}
	readInbox(t, r.cli, string(r.bot.SessionID), 0)
	mark = len(r.app.Log())
	sendAgentMessage(t, r.cli, "reviewer", string(r.bot.SessionID), "the build is red")
	r.HeadlessTask().Answer("The build is red.")
	turnEnded(r.app, string(r.bot.SessionID), mark)
	phone.expect("waiting", "The build is red.")
	r.awaitOwed("after a turn that tells", "The build is red.")
}

func TestATurnThatFailsAfterTheBotHidItShows(t *testing.T) {
	r := newRoutineWorld(t)
	registerSessions(t, r.world, r.cli, "lead")
	screen := watchChat(t, r.app, string(r.bot.SessionID), "screen-1", nil)
	sendAgentMessage(t, r.cli, "lead", string(r.bot.SessionID), "the build is red")
	task := r.HeadlessTask()
	if err := r.hides(r.bot.SessionID); err != nil {
		t.Fatalf("hide the turn: %v", err)
	}
	task.Fail("the network is down")
	screen.awaitRow(func(row chatRow) bool { return row.Tag == "end" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
}
