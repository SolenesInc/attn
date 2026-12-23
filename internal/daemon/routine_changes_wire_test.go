package daemon_test

import (
	"encoding/json"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	at0900         = "2099-01-05T09:00"
	at0700         = "2099-01-05T07:00"
	rentPrompt     = "Check the rent."
	rentAndWater   = "Check the rent.\nList the water bills."
	noLongerStands = "\nWhat was taken out no longer applies, even if the user asked for it before the change."
	waterReverted  = "attn: The user reverted the last change to this routine.\nTaken out:\nRent check · Once on Mon 5 Jan 2099 at 07:00\nList the water bills.\nPut back:\nRent check · Once on Mon 5 Jan 2099 at 09:00" + noLongerStands
	waterChanged   = "attn: This routine was changed, and not by you.\nTaken out:\nRent check · Once on Mon 5 Jan 2099 at 07:00\nList the water bills.\nPut in:\nRent check · Once on Mon 5 Jan 2099 at 09:00" + noLongerStands
)

func (r *routineWorld) asBot(name string, args any) {
	r.t.Helper()
	r.asAgentIn(r.bot.SessionID, name, args)
}

func (r *routineWorld) asAgentIn(chat protocol.SessionID, name string, args any) {
	r.t.Helper()
	var out json.RawMessage
	if err := r.cli.RunCommand(name, chat, args, &out); err != nil {
		r.t.Fatalf("%s from the agent in %s: %v", name, chat, err)
	}
}

func (r *routineWorld) inApp(id string, msg any) {
	r.t.Helper()
	if answer := outcomeOf(r.app, msg, id); answer.Outcome != protocol.CommandOutcomeOk {
		r.t.Fatalf("the app's %T = %+v, want ok", msg, answer)
	}
}

func (r *routineWorld) revertInApp(routine int) {
	r.t.Helper()
	r.request++
	id := "revert-" + strconv.Itoa(r.request)
	r.inApp(id, protocol.RoutineRevertMessage{Cmd: protocol.CmdRoutineRevert, RequestID: id, Routine: routine})
}

func (r *routineWorld) editInApp(routine int, at, prompt string) {
	r.t.Helper()
	r.request++
	id := "edit-" + strconv.Itoa(r.request)
	r.inApp(id, protocol.RoutineSetMessage{Cmd: protocol.CmdRoutineSet, RequestID: id, Routine: routine, At: &at, Prompt: &prompt})
}

func (r *routineWorld) rentOnce() protocol.Routine {
	r.t.Helper()
	return runBot[protocol.Routine](r.t, r.cli, "routine new", command.RoutineNewArgs{Bot: r.bot.ID, Name: "Rent check", Prompt: rentPrompt, At: at0900})
}

func (r *routineWorld) botAddsWater() {
	r.t.Helper()
	r.asBot("routine set", command.RoutineSetArgs{Routine: "Rent check", At: at0700, Prompt: rentAndWater})
}

// givenTalk runs the routine and returns what its prompt holds of the bot chat.
func (r *routineWorld) givenTalk(routine protocol.Routine) string {
	r.t.Helper()
	r.advance(time.Minute)
	r.run(routine.Name)
	asked := r.HeadlessTask()
	before, _, found := strings.Cut(asked.Prompt, "\n\nThe routine:\n")
	if !found || !strings.HasPrefix(before, "Run your routine ") {
		r.t.Fatalf("the run was asked %q, want what it is to do first and the routine named at the end", asked.Prompt)
	}
	_, talk, _ := strings.Cut(before, "oldest first:\n")
	asked.Answer(noReply)
	r.awaitOutcome(routine.ID, "no_reply")
	r.advance(time.Minute)
	return talk
}

func TestARoutineRunIsToldWhatOthersChangedInItsRoutineSinceItsLastRun(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.rentOnce()
	require := func(step, want string) {
		t.Helper()
		if got := r.givenTalk(rent); got != want {
			t.Fatalf("%s: the run was given the talk\n%s\n\nwant\n%s", step, got, want)
		}
	}
	require("the user made the routine", "")

	r.talk("Run it at 07:00 and list the water bills too.", "Done, from tomorrow.")
	r.botAddsWater()
	r.revertInApp(rent.ID)
	r.talk("I am away on Friday.", "Noted.")
	require("the user reverted the bot's change", "User: Run it at 07:00 and list the water bills too.\nYou: Done, from tomorrow.\n"+waterReverted+"\nUser: I am away on Friday.\nYou: Noted.")
	require("nothing changed since the last run", "")

	r.botAddsWater()
	require("the bot changed the routine", "")
	r.asAgentIn(r.chatOf(rent.ID), "routine set", command.RoutineSetArgs{Routine: "Rent check", Prompt: rentPrompt})
	require("a run changed its own routine", "")
	r.asBot("routine revert", command.RoutineRevertArgs{Routine: "Rent check"})
	require("the bot reverted its own change", "")
	r.editInApp(rent.ID, at0900, rentPrompt)
	require("the user edited the page, and nobody wrote", waterChanged)

	r.botAddsWater()
	r.revertInApp(rent.ID)
	r.revertInApp(rent.ID)
	require("the user reverted the Revert", "")
	r.revertInApp(rent.ID)
	require("the user reverted their own Revert after a run", waterChanged)

	r.editInApp(rent.ID, at0900, rentAndWater)
	require("the user only added a line", "attn: This routine was changed, and not by you.\nPut in:\nList the water bills.")

	r.botAddsWater()
	r.revertInApp(rent.ID)
	r.talk("I pay the water myself.", "Noted.")
	r.editInApp(rent.ID, at0900, rentPrompt)
	require("the user reverted the bot's change, wrote, and edited the page", "User: I pay the water myself.\nYou: Noted.\n"+waterChanged)
}

func TestARoutineRunIsToldOfAnotherAgentsRevertAsAChangeAndNothingOfAnotherRoutine(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.rentOnce()
	deposit := runBot[protocol.Routine](t, r.cli, "routine new", command.RoutineNewArgs{Bot: r.bot.ID, Name: "Deposit", Prompt: "Check the deposit.", At: at0900})
	clerk := runBot[protocol.Bot](t, r.cli, "bot new", command.BotNewArgs{Name: "Clerk"})
	r.botAddsWater()
	r.asAgentIn(clerk.SessionID, "routine revert", command.RoutineRevertArgs{Bot: r.bot.ID, Routine: "Rent check"})
	if got := r.givenTalk(deposit); got != "" {
		t.Errorf("the run of another routine was given the talk\n%s\n\nwant none", got)
	}
	if got := r.givenTalk(rent); got != waterChanged {
		t.Errorf("after another agent's Revert the run was given the talk\n%s\n\nwant\n%s", got, waterChanged)
	}
}

func TestARoutineRunIsToldOfARevertThatIsOlderThanTheMessagesItGets(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.rentOnce()
	r.botAddsWater()
	r.revertInApp(rent.ID)
	for i := range 5 {
		r.talk("question "+strconv.Itoa(i), strings.Repeat(strconv.Itoa(i), 2000))
	}
	talk := r.givenTalk(rent)
	if !strings.HasPrefix(talk, waterReverted+"\nUser: question 2\n") {
		t.Errorf("the run was given the talk\n%s\n\nwant the Revert first, then the messages that fit", talk)
	}
}

func TestARoutineRunIsToldOfAChangeWhoseEarlierTextIsNoLongerKept(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.rentOnce()
	r.botAddsWater()
	r.revertInApp(rent.ID)
	for i := range 10 {
		r.asBot("routine set", command.RoutineSetArgs{Routine: "Rent check", Prompt: rentPrompt + strconv.Itoa(i)})
	}
	if got, want := r.givenTalk(rent), "attn: This routine was changed, and not by you."+noLongerStands; got != want {
		t.Errorf("the run was given the talk\n%s\n\nwant\n%s", got, want)
	}
}

func TestARoutineRunGetsWhatTheUserWroteWhileItsChatStarted(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.rentOnce()
	starting := r.PauseAt(pausepoint.SessionLinkSetting)
	r.app.Send(protocol.RoutineRunMessage{Cmd: protocol.CmdRoutineRun, RequestID: "run-1", Routine: rent.ID})
	starting.Await()
	r.talk("I paid the rent.", "Noted.")
	starting.Release()
	asked := r.HeadlessTask()
	if !strings.Contains(asked.Prompt, "User: I paid the rent.\nYou: Noted.\n\nThe routine:") {
		t.Errorf("the run was asked %q, want what the user wrote while the routine chat started", asked.Prompt)
	}
	asked.Answer(noReply)
	r.awaitOutcome(rent.ID, "no_reply")
}
