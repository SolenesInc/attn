package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// restartsWithKey restarts the home after change, which has the path of its agent key.
func (r *routineWorld) restartsWithKey(change func(path string) error) {
	r.t.Helper()
	r.world.stop()
	if err := change(filepath.Join(r.Dir, "agent-key")); err != nil {
		r.t.Fatal(err)
	}
	r.start()
	r.reconnect()
}

func damagedKey(path string) error { return os.WriteFile(path, []byte("damaged"), 0o600) }

// toolsOff is why no bot starts in this home while its agent key is damaged.
func (r *routineWorld) toolsOff() string {
	return "bots need attn's tools, and attn cannot use its key for them. Delete " + filepath.Join(r.Dir, "agent-key") + " and restart the daemon: attn makes a new key"
}

func (r *routineWorld) awaitRefusal() {
	r.t.Helper()
	r.awaitRow(r.bot.SessionID, func(row chatRow) bool {
		return row.Tag == "end" && row.Message == "attn could not start the agent: "+r.toolsOff()
	})
}

func TestNoBotStartsWithoutAttnsToolsAndTheMessageItWasSentGoesOutOnContinueOnceTheKeyIsReplaced(t *testing.T) {
	r := newRoutineWorld(t)
	r.restartsWithKey(damagedKey)

	r.refused("bot new", command.BotNewArgs{Name: "Quill"}, "", r.toolsOff())
	if _, err := os.Stat(filepath.Join(filepath.Dir(r.bot.Folder), "quill")); !os.IsNotExist(err) {
		t.Errorf("the folder of the bot that was not made: %v, want none", err)
	}
	if bots := r.App().Initial.Bots; len(bots) != 1 {
		t.Errorf("after the refusal the profile has the bots %+v, want Ledger alone", bots)
	}
	r.say(r.bot.SessionID, "which receipts came in?")
	r.awaitRefusal()
	mark := len(r.app.Log())
	ordinary := acpChat(t, r.world, r.app, fakeagent.Claude, "find the flaky test")
	task := r.HeadlessTask()
	if task.Prompt != "find the flaky test" {
		t.Fatalf("the ordinary chat's agent was handed %q, want its first message", task.Prompt)
	}
	task.Answer("found it")
	turnEnded(r.app, ordinary, mark)

	r.restartsWithKey(os.Remove)
	if !slices.ContainsFunc(r.rows(r.bot.SessionID), func(row chatRow) bool { return row.Tag == "user" && row.Text == "which receipts came in?" }) {
		t.Fatal("after the restart the refused message is not in the bot's chat")
	}
	requireTalked(t, "continue", talkToChat(r.app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: r.bot.SessionID}))
	if sent := r.HeadlessTask(); sent.Prompt != "which receipts came in?" {
		t.Fatalf("on continue the bot was handed %q, want the refused message", sent.Prompt)
	} else {
		sent.Answer("Two receipts.")
	}
	r.awaitRow(r.bot.SessionID, func(row chatRow) bool { return row.Tag == "assistant" && row.Text == "Two receipts." })
}

func TestARoutinesRunWithoutAttnsToolsFailsWithTheReasonInTheBotsChat(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.restartsWithKey(damagedKey)
	_ = r.cli.RunCommand("routine run", "", command.RoutineRunArgs{Bot: r.bot.ID, Routine: "Rent check"}, &protocol.RoutineRun{})
	line := "Rent check · " + r.dueClock(r.awaitOutcome(rent.ID, "failed")) + " · " + r.toolsOff()
	r.awaitOwed("after the run that could not start", line)
	r.requireRunCards("after the run that could not start", line)

	r.restartsWithKey(os.Remove)
	r.run("Rent check")
	r.HeadlessTask().Answer("Rent is due.")
	r.takesNote("Rent is due.")
}

func TestABotMovedToAnotherHarnessWithoutAttnsToolsRefusesItsMessagesAndItsRoutinesOpenChat(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	r := routineWorldIn(t, w)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask().Answer("NO_REPLY")
	r.awaitOutcome(rent.ID, "no_reply")
	r.restartsWithKey(damagedKey)

	switchTo(t, r.app, string(r.bot.SessionID), "model-1", fakeagent.Codex, "gpt-6.2-astra")
	r.say(r.bot.SessionID, "which receipts came in?")
	r.awaitRefusal()
	_ = r.cli.RunCommand("routine run", "", command.RoutineRunArgs{Bot: r.bot.ID, Routine: "Rent check"}, &protocol.RoutineRun{})
	failed := r.awaitOutcome(rent.ID, "failed")
	if !strings.Contains(protocol.Deref(failed.Line), r.toolsOff()) {
		t.Errorf("the run in the open routine chat reads %+v, want failed as %q", failed, r.toolsOff())
	}
	testworld.AwaitSessionFromConnect(r.App(), string(r.chatOf(rent.ID)), func(s protocol.Session) bool { return s.Agent == string(fakeagent.Codex) })
}
