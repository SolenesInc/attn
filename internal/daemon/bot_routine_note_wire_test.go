package daemon_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	mailLine   = "Read the new mail."
	ordersLine = "List the orders waiting to be packed."
	stockLine  = "Count the stock."
	mailTitle  = "Morning check-in · Weekdays at 08:30"

	byTheUsersRevert = "The user reverted the last change to your routine \"Morning check-in\"."
	byOthers         = "Your routine \"Morning check-in\" was changed, and not by you."
	noLongerHolds    = "What was removed no longer applies, even if the user asked for it before the change."
)

func routineNote(lines ...string) string {
	return "<attn-note kind=\"routine-change\">\n" + strings.Join(lines, "\n") + "\n</attn-note>"
}

// routines runs a routine command as the agent of session, or as the user when session is "".
func (b *changedBot) routines(session protocol.SessionID, name string, args any) {
	b.t.Helper()
	var out json.RawMessage
	if err := b.cli.RunCommand(name, session, args, &out); err != nil {
		b.t.Fatalf("%s from the session %q: %v", name, session, err)
	}
}

func (b *changedBot) makesRoutine(session protocol.SessionID, name string, lines ...string) protocol.Routine {
	b.t.Helper()
	var made protocol.Routine
	if err := b.cli.RunCommand("routine new", session, command.RoutineNewArgs{Bot: b.bot.ID, Name: name, Prompt: strings.Join(lines, "\n"), Cron: "30 8 * * 1-5"}, &made); err != nil {
		b.t.Fatal(err)
	}
	return made
}

func (b *changedBot) setsRoutine(session protocol.SessionID, name string, lines ...string) {
	b.t.Helper()
	b.routines(session, "routine set", command.RoutineSetArgs{Bot: b.bot.ID, Routine: name, Prompt: strings.Join(lines, "\n")})
}

func (b *changedBot) revertsRoutine(session protocol.SessionID, name string) {
	b.t.Helper()
	b.routines(session, "routine revert", command.RoutineRevertArgs{Bot: b.bot.ID, Routine: name})
}

func (b *changedBot) removesRoutine(session protocol.SessionID, name string) {
	b.t.Helper()
	b.routines(session, "routine remove", command.RoutineRemoveArgs{Bot: b.bot.ID, Routine: name})
}

func TestABotReadsOnceWithTheNextMessageWhatOthersChangedInItsRoutines(t *testing.T) {
	for _, fake := range append(chatFakes(), acpChatFake(fakeagent.OpenCode)) {
		t.Run(fake.name, func(t *testing.T) {
			b := newChangedBot(t, fake)
			own := b.bot.SessionID
			b.makesRoutine(own, "Morning check-in", mailLine)
			b.makesRoutine(own, "Stock", stockLine)
			b.requireNoNote("in a new chat", "hello")

			b.setsRoutine(own, "Morning check-in", mailLine, ordersLine)
			b.requireNoNote("after its own change", "list the orders too")
			b.revertsRoutine("", "Morning check-in")
			b.restartHome()
			reverted := routineNote(byTheUsersRevert, "Removed:", ordersLine, noLongerHolds)
			b.requireNote("after the user's Revert and a restart of the home", "and now?", reverted)
			b.restartHome()
			b.requireNoNote("once it read of the Revert, after another restart", "and after that?")

			b.sets("", "Reply in Swedish.")
			b.setsRoutine("", "Stock", "Count the pots.")
			b.setsRoutine("", "Morning check-in", "Read all mail.")
			b.requireNote("after changes of its instructions and of two routines", "och nu?",
				changedNote("", "Reply in Swedish."),
				routineNote("Your routine \"Stock\" was changed, and not by you.", "Removed:", stockLine, "Added:", "Count the pots.", noLongerHolds),
				routineNote(byOthers, "Removed:", mailLine, "Added:", "Read all mail.", noLongerHolds))

			var said []string
			for _, row := range readChatRows(t, b.app, protocol.ChatRowsMessage{SessionID: own}).Rows {
				if row.Tag == "user" || row.Tag == "attn" {
					said = append(said, row.Text)
				}
			}
			if want := []string{"hello", "list the orders too", "and now?", "and after that?", "och nu?"}; !slices.Equal(said, want) {
				t.Fatalf("the chat shows %q, want the user's words alone, %q", said, want)
			}
		})
	}
}

func TestTheNoteOnABotsRoutineNamesWhatOthersChangedAndStillHolds(t *testing.T) {
	const name = "Morning check-in"
	const user = protocol.SessionID("")
	b := newChangedBot(t, attnxChatFake())
	own := b.bot.SessionID
	other := protocol.SessionID(attnxChatFake().idle(t, b.world, b.app))
	b.reads("hello")
	var checkIn protocol.Routine
	for _, tc := range []struct {
		name    string
		changes func()
		note    string
	}{
		{"the bot reverts its own change", func() { b.setsRoutine(own, name, mailLine, ordersLine); b.revertsRoutine(own, name) }, ""},
		{"the user reverts what the bot removed", func() { b.setsRoutine(own, name, ordersLine); b.revertsRoutine(user, name) },
			routineNote(byTheUsersRevert, "Removed:", ordersLine, "Restored:", mailLine, noLongerHolds)},
		{"another agent reverts the bot's change", func() { b.setsRoutine(own, name, mailLine, ordersLine); b.revertsRoutine(other, name) },
			routineNote(byOthers, "Removed:", ordersLine, noLongerHolds)},
		{"the user reverts twice", func() {
			b.setsRoutine(own, name, mailLine, ordersLine)
			b.revertsRoutine(user, name)
			b.revertsRoutine(user, name)
		}, ""},
		{"the user only adds", func() { b.setsRoutine(user, name, mailLine, ordersLine) }, routineNote(byOthers, "Added:", ordersLine)},
		{"the user renames it", func() {
			b.routines(user, "routine set", command.RoutineSetArgs{Bot: b.bot.ID, Routine: name, Name: "Mail"})
		}, routineNote("Your routine \"Mail\" was changed, and not by you.", "Removed:", mailTitle, "Added:", "Mail · Weekdays at 08:30", noLongerHolds)},
		{"the user removes it", func() { b.removesRoutine(user, name) },
			routineNote(byOthers, "Removed:", mailTitle, mailLine, noLongerHolds)},
		{"the user reverts the bot's removal", func() { b.removesRoutine(own, name); b.revertsRoutine(user, strconv.Itoa(checkIn.ID)) },
			routineNote(byTheUsersRevert, "Restored:", mailTitle, mailLine)},
		{"the user changes it and the bot removes it", func() { b.setsRoutine(user, name, ordersLine); b.removesRoutine(own, name) }, ""},
		{"more changes than attn keeps, the first by the user", func() {
			b.setsRoutine(user, name, ordersLine)
			for n := range 11 {
				b.setsRoutine(own, name, fmt.Sprint("Rule ", n))
			}
		}, routineNote(byOthers, noLongerHolds)},
	} {
		checkIn = b.makesRoutine(own, name, mailLine)
		b.reads("ready?")
		tc.changes()
		if tc.note == "" {
			b.requireNoNote("when "+tc.name, "and now?")
		} else {
			b.requireNote("when "+tc.name, "and now?", tc.note)
		}
		b.requireNoNote("the message after "+tc.name, "and now?")
		b.forgetsRoutines()
	}

	b.makesRoutine(own, name, mailLine)
	b.revertsRoutine(user, name)
	b.requireNote("when the user reverts the making of it", "and now?", routineNote(byTheUsersRevert, "Removed:", mailTitle, mailLine, noLongerHolds))

	b.makesRoutine(user, "Stock", stockLine)
	b.setsRoutine(user, "Stock", ordersLine)
	b.requireNoNote("when the user makes a routine", "and now?")
	b.setsRoutine(user, "Stock", stockLine)
	b.requireNote("when the user changes a routine that they made", "and now?",
		routineNote("Your routine \"Stock\" was changed, and not by you.", "Removed:", ordersLine, "Added:", stockLine, noLongerHolds))

	b.makesRoutine(user, "Rent", mailLine)
	b.setsRoutine(own, "Rent", mailLine, ordersLine)
	b.revertsRoutine(user, "Rent")
	b.requireNote("when the user reverts the bot's change of a routine that they just made", "and now?",
		routineNote("The user reverted the last change to your routine \"Rent\".", "Removed:", ordersLine, noLongerHolds))
}

// forgetsRoutines has the bot remove every routine it has.
func (b *changedBot) forgetsRoutines() {
	b.t.Helper()
	var listed protocol.RoutineListResult
	if err := b.cli.RunCommand("routine ls", "", command.RoutineLsArgs{Bot: b.bot.ID}, &listed); err != nil {
		b.t.Fatal(err)
	}
	for _, routine := range listed.Routines {
		b.removesRoutine(b.bot.SessionID, routine.Name)
	}
}

func TestTheNoteOnABotsRoutineWaitsForAPromptAndForAHarnessThatHasNotReadIt(t *testing.T) {
	b := newChangedBot(t, acpChatFake(fakeagent.OpenCode), fakeagent.Codex)
	session := string(b.bot.SessionID)
	b.makesRoutine(b.bot.SessionID, "Morning check-in", mailLine)
	b.reads("hello")
	b.setsRoutine(b.bot.SessionID, "Morning check-in", mailLine, ordersLine)
	b.reads("list the orders too")
	reverted := routineNote(byTheUsersRevert, "Removed:", ordersLine, noLongerHolds)

	switchTo(t, b.app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra")
	b.fake = acpChatFake(fakeagent.Codex)
	b.revertsRoutine("", "Morning check-in")
	b.requireNote("on Codex", "and now?", reverted)

	switchTo(t, b.app, session, "model-2", fakeagent.OpenCode, "opencode/big-pickle")
	b.fake = acpChatFake(fakeagent.OpenCode)
	b.requireNoNote("back on the harness that read the request, with a command", "/init")
	b.requireNote("back on the harness that read the request", "and here?", reverted)
	b.requireNoNote("once that harness read it", "and after that?")
}

func TestABotIsNotToldOfAChangeToAOneTimeRoutineThatIsGoneAfterItsTime(t *testing.T) {
	r := newRoutineWorld(t)
	at := r.now().In(time.UTC).Truncate(time.Minute).Add(time.Hour)
	once := runBot[protocol.Routine](t, r.cli, "routine new", command.RoutineNewArgs{Bot: r.bot.ID, Name: "Rent", Prompt: rentAndWater, At: at.Format("2006-01-02T15:04"), TimeZone: "UTC"})
	r.talk("hello", "hi")
	r.set("Rent", command.RoutineSetArgs{Prompt: rentPrompt})
	r.advance(at.Sub(r.now()) + daemon.AutomationScheduleTick)
	r.HeadlessTask().Answer(noWords)
	r.advance(daemon.AutomationScheduleTick)
	var left protocol.RoutineListResult
	if err := r.cli.RunCommand("routine ls", "", command.RoutineLsArgs{Bot: r.bot.ID}, &left); err != nil || len(left.Routines) != 0 {
		t.Fatalf("after its time the routines are %+v (%v), want routine %d gone", left.Routines, err, once.ID)
	}
	r.say(r.bot.SessionID, "and now?")
	asked := r.HeadlessTask()
	if asked.Prompt != "and now?" {
		t.Fatalf("after the routine ran and went the bot's agent reads %q, want the user's words alone", asked.Prompt)
	}
	asked.Answer("ok")
}
