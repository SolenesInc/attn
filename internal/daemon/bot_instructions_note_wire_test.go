package daemon_test

import (
	"fmt"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const noLongerApplies = "\n\nWhat was removed no longer applies, even if the user asked for it before the change."

func instructionsNote(text string) string {
	return "<attn-note kind=\"instructions\">\n" + text + "\n</attn-note>"
}

// changedNote is the note on one change that the bot did not make and that was no single Revert of its own.
func changedNote(removed, added string) string {
	text := "Your instructions were changed, and not by you."
	if removed != "" {
		text += "\n\nRemoved:\n" + removed
	}
	if added != "" {
		text += "\n\nAdded:\n" + added
	}
	if removed != "" {
		text += noLongerApplies
	}
	return instructionsNote(text)
}

// changedBot is an idle bot on one harness whose instructions the bot itself, the user and other agents change.
type changedBot struct {
	*world
	t    *testing.T
	fake chatFake
	app  *testworld.Peer
	cli  *client.Client
	bot  protocol.Bot
	said int
}

func newChangedBot(t *testing.T, fake chatFake, others ...fakeagent.Harness) *changedBot {
	t.Helper()
	w := newWorld(t, append(others, fake.harness)...)
	b := &changedBot{world: w, t: t, fake: fake}
	turnChatsOn(t, w.App(), fake.harness)
	b.app, b.cli, b.bot = idleBot(t, w, fake.harness)
	return b
}

func (b *changedBot) runAs(session protocol.SessionID, name string, args any) {
	b.t.Helper()
	var changed protocol.Bot
	if err := b.cli.RunCommand(name, session, args, &changed); err != nil {
		b.t.Fatalf("%s from the session %q: %v", name, session, err)
	}
}

func (b *changedBot) sets(session protocol.SessionID, text string) {
	b.t.Helper()
	b.runAs(session, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: &text})
}

func (b *changedBot) reverts(session protocol.SessionID) {
	b.t.Helper()
	b.runAs(session, "bot revert", command.BotRevertArgs{Bot: "Ledger", What: "instructions"})
}

func (b *changedBot) restartHome() {
	b.t.Helper()
	b.restart()
	b.app, b.cli = b.App(), b.Client()
	testworld.AwaitSessionFromConnect(b.app, string(b.bot.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
}

// reads says words to the bot and returns what its agent reads.
func (b *changedBot) reads(words string) string {
	b.t.Helper()
	b.said++
	session := string(b.bot.SessionID)
	mark := sendToChat(b.t, b.app, session, fmt.Sprint("words-", b.said), words)
	if b.fake.harness == fakeagent.Claude {
		task := b.HeadlessTask()
		task.Answer("ok")
		turnEnded(b.app, session, mark)
		return task.Prompt
	}
	read := b.fake.prompted(b.t, b.world, session)
	turnEnded(b.app, session, mark)
	return read
}

func (b *changedBot) requireNote(when, words string, notes ...string) {
	b.t.Helper()
	read, want := b.reads(words), strings.Join(notes, "\n\n")
	if strings.Count(read, "<attn-note kind=") != len(notes) || !strings.HasSuffix(strings.TrimSuffix(strings.TrimSuffix(read, words), "\n\n"), want) {
		b.t.Fatalf("%s the bot's agent reads %q, want in front of %q\n%s", when, read, words, want)
	}
}

func (b *changedBot) requireNoNote(when, words string) {
	b.t.Helper()
	if read := b.reads(words); strings.Contains(read, "<attn-note kind=") || !strings.HasSuffix(read, words) {
		b.t.Fatalf("%s the bot's agent reads %q, want no note", when, read)
	}
}

func TestABotReadsOnceWithTheNextMessageWhichOfItsInstructionsTheUserRemoved(t *testing.T) {
	for _, fake := range append(chatFakes(), acpChatFake(fakeagent.OpenCode)) {
		t.Run(fake.name, func(t *testing.T) {
			b := newChangedBot(t, fake)
			b.sets("", "Reply in English.\nEnd every reply with BASALT on a line of its own.")
			b.requireNoNote("in a new chat", "hello")

			b.sets(b.bot.SessionID, "Reply in English.\nEnd every reply with MAPLE on a line of its own.")
			b.requireNoNote("after its own change", "how are you?")
			reverted := outcomeOf(b.app, protocol.BotRevertMessage{Cmd: protocol.CmdBotRevert, RequestID: "revert-1", Bot: b.bot.ID, What: protocol.BotTextInstructions}, "revert-1")
			if reverted.Outcome != protocol.CommandOutcomeOk {
				t.Fatalf("the card's Revert = %+v", reverted)
			}
			b.requireNote("after the user's Revert", "and now?", instructionsNote("The user reverted the last change to your instructions.\n\nRemoved:\nEnd every reply with MAPLE on a line of its own.\n\nRestored:\nEnd every reply with BASALT on a line of its own."+noLongerApplies))
			b.requireNoNote("once it read of the Revert", "and after that?")

			setFromPage(t, b.app, "page-1", protocol.BotSetMessage{Instructions: protocol.Ptr("Reply in the language the user writes in.\nEnd every reply with BASALT on a line of its own.")})
			b.restartHome()
			b.requireNote("after an edit on the page and a restart of the home", "och nu?", changedNote("Reply in English.", "Reply in the language the user writes in."))
			b.restartHome()
			b.requireNoNote("after a restart with nothing new", "och sen?")

			var said []string
			for _, row := range readChatRows(t, b.app, protocol.ChatRowsMessage{SessionID: b.bot.SessionID}).Rows {
				if row.Tag == "user" {
					said = append(said, row.Text)
				}
			}
			if want := []string{"hello", "how are you?", "and now?", "and after that?", "och nu?", "och sen?"}; !slices.Equal(said, want) {
				t.Fatalf("the chat shows the user's messages as %q, want their words alone, %q", said, want)
			}
		})
	}
}

func TestTheNoteOnABotsInstructionsNamesTheLinesThatOthersChangedSinceItsLastMessage(t *testing.T) {
	const base = "Be brief."
	const user = protocol.SessionID("")
	b := newChangedBot(t, attnxChatFake())
	bot := b.bot.SessionID
	other := protocol.SessionID(attnxChatFake().idle(t, b.world, b.app))
	for _, tc := range []struct {
		name    string
		changes func()
		note    string
	}{
		{"the bot adds a line", func() { b.sets(bot, base+"\nX") }, ""},
		{"the bot reverts its own line", func() { b.sets(bot, base+"\nX"); b.reverts(bot) }, ""},
		{"the user reverts the bot's line", func() { b.sets(bot, base+"\nX"); b.reverts(user) },
			instructionsNote("The user reverted the last change to your instructions.\n\nRemoved:\nX" + noLongerApplies)},
		{"the user reverts what the bot removed", func() { b.sets(bot, ""); b.reverts(user) },
			instructionsNote("The user reverted the last change to your instructions.\n\nRestored:\n" + base)},
		{"another agent reverts the bot's line", func() { b.sets(bot, base+"\nX"); b.reverts(other) },
			changedNote("X", "")},
		{"the user reverts another agent's line", func() { b.sets(other, base+"\nX"); b.reverts(user) }, ""},
		{"the user reverts the bot's line after another agent's", func() { b.sets(other, base+"\nX"); b.sets(bot, base+"\nX\nY"); b.reverts(user) },
			changedNote("Y", "")},
		{"the user reverts twice", func() { b.sets(bot, base+"\nX"); b.reverts(user); b.reverts(user) }, ""},
		{"the user reverts and the bot adds another line", func() { b.sets(bot, base+"\nX"); b.reverts(user); b.sets(bot, base+"\nY") },
			changedNote("X", "")},
		{"the user reverts and the bot adds the line again", func() { b.sets(bot, base+"\nX"); b.reverts(user); b.sets(bot, base+"\nX") }, ""},
		{"the user only adds", func() { b.sets(user, base+"\nX\n\nY") }, changedNote("", "X\nY")},
		{"the user moves a line", func() { b.sets(bot, base+"\nX"); b.sets(user, "X\n\n"+base) }, ""},
		{"the user removes one of two equal lines", func() { b.sets(bot, base+"\nX\nX"); b.sets(user, base+"\nX") }, ""},
		{"the user changes the description", func() {
			b.runAs(user, "bot set", command.BotSetArgs{Bot: "Ledger", Description: protocol.Ptr("Tracks rent")})
		}, ""},
		{"more changes than attn keeps, the last by the user", func() {
			for n := range 11 {
				b.sets(bot, fmt.Sprint("Rule ", n))
			}
			b.sets(user, base)
		}, instructionsNote("Your instructions were changed, and not by you. A rule that was removed from them no longer applies, even if the user asked for it before the change.")},
		{"more changes than attn keeps, all by the bot", func() {
			for n := range 11 {
				b.sets(bot, fmt.Sprint("Rule ", n))
			}
		}, ""},
	} {
		b.sets(bot, base)
		b.reads("ready?")
		tc.changes()
		if tc.note == "" {
			b.requireNoNote("when "+tc.name, "and now?")
		} else {
			b.requireNote("when "+tc.name, "and now?", tc.note)
		}
	}
}

func TestTheNoteOnABotsInstructionsWaitsWhileItsAgentStillHasTheOldOnes(t *testing.T) {
	note := changedNote("Reply in English.", "Reply in Swedish.")
	t.Run("a message that steers a run", func(t *testing.T) {
		fake := attnxChatFake()
		b := newChangedBot(t, fake)
		b.sets("", "Reply in English.")
		b.reads("hello")
		session := string(b.bot.SessionID)
		words, release := fake.held(t)
		mark := sendToChat(t, b.app, session, "held", words)
		fake.prompted(t, b.world, session)
		b.sets("", "Reply in Swedish.")
		sendToChat(t, b.app, session, "steer", "only the last one")
		if got := fake.readsSteer(b.world); got != "only the last one" {
			t.Fatalf("the message sent into the run reaches the agent as %q, want the words alone", got)
		}
		release()
		turnEnded(b.app, session, mark)
		b.requireNote("after that run", "and now?", note)
	})
	t.Run("background work", func(t *testing.T) {
		b := newChangedBot(t, claudeChatFake())
		b.sets("", "Reply in English.")
		session := string(b.bot.SessionID)
		mark := sendToChat(t, b.app, session, "work-1", "start background work")
		b.HeadlessTask().AnswerWithCacheThenIdle("started", 1_000, 5*time.Minute, "bg-1")
		restsOnBackground(b.app, session, mark)
		b.HeadlessTask().SetBackgroundTasks("bg-1")

		b.sets("", "Reply in Swedish.")
		mark = sendToChat(t, b.app, session, "work-2", "how is it going?")
		working := b.HeadlessTask()
		if working.Prompt != "how is it going?" {
			t.Fatalf("while its background work keeps the agent on the old instructions it reads %q, want the words alone", working.Prompt)
		}
		working.AnswerWithCacheThenIdle("still going", 1_000, 5*time.Minute, "bg-1")
		restsOnBackground(b.app, session, mark)
		b.HeadlessTask().SetBackgroundTasks()
		working.AwaitExited()
		b.requireNote("once the work ended", "and now?", note)
	})
	t.Run("a compaction while idle", func(t *testing.T) {
		b := newChangedBot(t, claudeChatFake())
		setSetting(t, b.app, "chat_idle_compaction_enabled", "true")
		b.sets("", "Reply in English.")
		session := string(b.bot.SessionID)
		mark := sendToChat(t, b.app, session, "fill-1", "fill")
		b.HeadlessTask().AnswerWithCache("filled", 200_000, time.Hour)
		turnEnded(b.app, session, mark)
		b.awaitArmed(harness.ChatCompactTimer)

		b.sets("", "Reply in Swedish.")
		b.advance(58 * time.Minute)
		compacting := b.HeadlessTask()
		if compacting.Prompt != "/compact" {
			t.Fatalf("the idle compaction reaches the agent as %q, want it alone", compacting.Prompt)
		}
		screen := watchChat(t, b.app, session, "screen-1", nil)
		compacting.StartCompacting()
		screen.awaitState(statusIs(protocol.ChatStatusCompacting))
		b.HeadlessTask().Compacted(200_000, 15_000)
		b.HeadlessTask().Answer("")
		screen.awaitState(statusIs(protocol.ChatStatusIdle))
		b.requireNote("after the compaction", "and now?", note)
	})
	t.Run("a slash command", func(t *testing.T) {
		b := newChangedBot(t, acpChatFake(fakeagent.OpenCode))
		b.sets("", "Reply in English.")
		b.reads("hello")
		b.sets("", "Reply in Swedish.")
		if got := b.reads("/init"); got != "/init" {
			t.Fatalf("a command reaches the agent as %q, want it alone", got)
		}
		b.requireNote("after the command", "and now?", note)
	})
}

func TestAHarnessThatABotComesBackToReadsWhatWasRemovedWhileItWasAway(t *testing.T) {
	reverted := instructionsNote("The user reverted the last change to your instructions.\n\nRemoved:\nEnd with MAPLE." + noLongerApplies)
	for _, back := range []struct {
		fake           chatFake
		model, command string
	}{
		{claudeChatFake(), "claude-sonnet-fake", ""},
		{acpChatFake(fakeagent.OpenCode), "opencode/big-pickle", "/init"},
	} {
		t.Run(string(back.fake.harness)+back.command, func(t *testing.T) {
			b := newChangedBot(t, back.fake, fakeagent.Codex)
			session := string(b.bot.SessionID)
			b.sets(b.bot.SessionID, "End with MAPLE.")
			b.reads("end every reply with maple from now on")

			switchTo(t, b.app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra")
			b.fake = acpChatFake(fakeagent.Codex)
			b.reverts("")
			b.requireNote("on Codex", "and now?", reverted)

			switchTo(t, b.app, session, "model-2", back.fake.harness, back.model)
			b.fake = back.fake
			if back.command != "" {
				b.requireNoNote("back on the harness whose session holds the request, with a command", back.command)
			}
			b.requireNote("back on the harness whose session holds the request", "and here?", reverted)
			b.requireNoNote("once that harness read it", "and after that?")
		})
	}
}

func TestAHarnessThatIsNewToABotsChatReadsWhatWasRemovedBeforeItCame(t *testing.T) {
	b := newChangedBot(t, claudeChatFake(), fakeagent.Codex)
	b.reads("hello")
	b.sets(b.bot.SessionID, "End with MAPLE.")
	b.reads("end every reply with maple from now on")
	b.reverts("")
	reverted := instructionsNote("The user reverted the last change to your instructions.\n\nRemoved:\nEnd with MAPLE." + noLongerApplies)
	b.requireNote("after the Revert", "and now?", reverted)

	switchTo(t, b.app, string(b.bot.SessionID), "model-1", fakeagent.Codex, "gpt-6.2-astra")
	b.fake = acpChatFake(fakeagent.Codex)
	b.requireNote("on a harness that is told of the request", "and here?", reverted)
	b.requireNoNote("once that harness read it", "and after that?")
}

func TestARoutineOfABotIsTheBotWhenItChangesTheInstructionsAndIsToldWhenTheUserDoes(t *testing.T) {
	r := newRoutineWorld(t)
	set := func(session protocol.SessionID, text string) {
		t.Helper()
		var changed protocol.Bot
		if err := r.cli.RunCommand("bot set", session, command.BotSetArgs{Bot: r.bot.ID, Instructions: &text}, &changed); err != nil {
			t.Fatal(err)
		}
	}
	set("", "Reply in English.")
	rent := r.hourly("Rent check", "Check whether the rent was paid.")
	r.nextHour()
	r.HeadlessTask().Answer(noWords)
	r.awaitOutcome(rent.ID, "no_reply")
	r.talk("hello", "hi")

	set(r.chatOf(rent.ID), "Reply in English.\nName the sum.")
	r.say(r.bot.SessionID, "and now?")
	told := r.HeadlessTask()
	if told.Prompt != "and now?" {
		t.Fatalf("after the bot's own routine changed its instructions the bot reads %q, want the words alone", told.Prompt)
	}
	told.Answer("ok")

	set("", "Reply in English.")
	r.say(r.chatOf(rent.ID), "and here?")
	want := changedNote("Name the sum.", "")
	if told := r.HeadlessTask(); told.Prompt != want+"\n\nand here?" {
		t.Fatalf("after the user removed a line the routine reads %q, want in front of the user's words\n%s", told.Prompt, want)
	}
}

func TestANoteOnABotsInstructionsThatItsAgentDiedBeforeReadingGoesWithTheNextWordsAndOnlyThem(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.OpenCode))
	owed := s.PauseEvery(pausepoint.ACPPromptOwed)
	s.Start()
	app := s.App()
	turnBotsOn(t, app)
	setSetting(t, app, "new_chat_harness", string(fakeagent.OpenCode))
	var made protocol.Bot
	s.Attn("bot", "new", "Ledger", "--json").JSON(t, &made)
	session := string(made.SessionID)
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	s.FireTimers(harness.ChatRetryTimer)
	say := func(request, words string) string {
		sending := sendToChat(t, app, session, request, words)
		owed.Await()
		owed.Release()
		got := s.AwaitACPRead(acpPrompt).Text
		turnEnded(app, session, sending)
		return got
	}
	botSetInstructions(t, s, "Ledger", "Reply in English.")
	say("words-1", "hello")

	botSetInstructions(t, s, "Ledger", "Reply in Swedish.")
	dying := sendToChat(t, app, session, "words-2", "are you there?")
	owed.Await()
	s.KillHarnessHosts()
	owed.Release()
	testworld.AwaitSessionSince(app, dying, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateWaitingInput })
	if rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: made.SessionID}).Rows; !strings.Contains(protocol.Deref(rows[len(rows)-1].failed().Details), "before it read") {
		t.Fatalf("the words sent to the dead agent end as %+v, want it said that the agent never read them", rows[len(rows)-1])
	}

	want := changedNote("Reply in English.", "Reply in Swedish.") + "and now?"
	if got := say("words-3", "and now?"); !strings.HasSuffix(got, want) {
		t.Fatalf("after the agent died before it read the note, the next prompt is %q, want it to end with %q", got, want)
	}
	if got := say("words-4", "still there?"); got != "still there?" {
		t.Fatalf("once the agent read the note the next prompt is %q, want the words alone", got)
	}
}
