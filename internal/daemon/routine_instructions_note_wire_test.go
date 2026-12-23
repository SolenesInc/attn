package daemon_test

import (
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	basalt        = "End with BASALT."
	maple         = "End with MAPLE."
	cedar         = "End with CEDAR."
	askedMaple    = "User: From now on, end with MAPLE.\nYou: Saved."
	mapleReverted = "The user reverted the last change to your instructions.\n\nTaken out:\n" + maple + "\n\nPut back:\n" + basalt + noLongerApplies
)

func (r *routineWorld) instructed(from protocol.SessionID, text string) {
	r.t.Helper()
	r.asAgentIn(from, "bot set", command.BotSetArgs{Bot: r.bot.ID, Instructions: &text})
}

func (r *routineWorld) revertsInstructions() {
	r.t.Helper()
	r.asAgentIn("", "bot revert", command.BotRevertArgs{Bot: r.bot.ID, What: "instructions"})
}

func (r *routineWorld) userAsksForMaple() {
	r.t.Helper()
	r.talk("From now on, end with MAPLE.", "Saved.")
	r.instructed(r.bot.SessionID, maple)
}

func TestARoutineRunReadsWhatOthersChangedInTheBotsInstructionsWhereTheyChangedIt(t *testing.T) {
	r := newRoutineWorld(t)
	r.instructed("", basalt)
	rent := r.rentOnce()
	require := func(step, want string) {
		t.Helper()
		if got := r.givenTalk(rent); got != want {
			t.Fatalf("%s: the run was given the talk\n%s\n\nwant\n%s", step, got, want)
		}
	}

	r.userAsksForMaple()
	r.revertsInstructions()
	r.talk("I am away on Friday.", "Noted.")
	require("the first run, after a Revert", askedMaple+"\n"+instructionsNote(mapleReverted)+"\nUser: I am away on Friday.\nYou: Noted.")
	require("nothing changed since the last run", "")

	r.userAsksForMaple()
	require("the bot changed its instructions", askedMaple)
	r.instructed(r.chatOf(rent.ID), basalt)
	require("a run changed the bot's instructions", "")
	r.instructed("", cedar)
	require("the user edited the page, and nobody wrote", changedNote(basalt, cedar))

	r.instructed("", basalt)
	r.talk("Which day is it?", "Friday.")
	r.instructed("", cedar)
	r.instructed("", maple)
	require("the user edited the page twice, before and after a message", "User: Which day is it?\nYou: Friday.\n"+changedNote(cedar, maple))

	r.botAddsWater()
	r.revertInApp(rent.ID)
	r.talk("I pay the water myself.", "Noted.")
	r.instructed("", cedar)
	require("the user reverted the routine and edited the instructions", waterReverted+"\nUser: I pay the water myself.\nYou: Noted.\n"+changedNote(maple, cedar))

	r.instructed("", basalt)
	r.givenTalk(rent)
	r.userAsksForMaple()
	r.revertsInstructions()
	mark := len(r.app.Log())
	r.say(r.chatOf(rent.ID), "and here?")
	r.HeadlessTask().Answer(noReply)
	turnEnded(r.app, string(r.chatOf(rent.ID)), mark)
	require("the routine's chat was told since its last run", askedMaple+"\n"+instructionsNote(mapleReverted))
}

func TestARoutineRunReadsAChangeOfTheInstructionsThatIsOlderThanTheMessagesItGets(t *testing.T) {
	r := newRoutineWorld(t)
	r.instructed("", basalt)
	rent := r.rentOnce()
	if got := r.givenTalk(rent); got != "" {
		t.Fatalf("the first run was given the talk\n%s\n\nwant none", got)
	}
	r.instructed(r.bot.SessionID, maple)
	r.revertsInstructions()
	for i := range 5 {
		r.talk("question "+strconv.Itoa(i), strings.Repeat(strconv.Itoa(i), 2000))
	}
	talk := r.givenTalk(rent)
	if !strings.HasPrefix(talk, instructionsNote(mapleReverted)+"\nUser: question 2\n") {
		t.Errorf("the run was given the talk\n%s\n\nwant the note first, then the messages that fit", talk)
	}
}

func TestARoutineRunReadsInFrontOfItsPromptOnlyWhatChangedAfterThePromptWasWritten(t *testing.T) {
	r := newRoutineWorld(t)
	r.instructed("", basalt)
	rent := r.rentOnce()
	r.givenTalk(rent)
	r.userAsksForMaple()
	r.revertsInstructions()

	delivering := r.PauseAt(pausepoint.SessionInputDelivering)
	r.app.Send(protocol.RoutineRunMessage{Cmd: protocol.CmdRoutineRun, RequestID: "run-late", Routine: rent.ID})
	delivering.Await()
	r.instructed("", cedar)
	delivering.Release()
	asked := r.HeadlessTask()
	if front, rest, _ := strings.Cut(asked.Prompt, "\n\nRun your routine "); front != changedNote(basalt, cedar) || !strings.Contains(rest, askedMaple+"\n"+instructionsNote(mapleReverted)+"\n\nThe routine:") {
		t.Errorf("the run was asked\n%s\n\nwant the later change in front, and the Revert after the messages", asked.Prompt)
	}
	asked.Answer(noReply)
	r.awaitOutcome(rent.ID, "no_reply")
}
