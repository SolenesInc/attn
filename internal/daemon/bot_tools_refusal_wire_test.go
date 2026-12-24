package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

func (r *routineWorld) keyFile() string { return filepath.Join(r.Dir, "agent-key") }

// restartsWithKey restarts the home after change, which has the path of its agent key.
func (r *routineWorld) restartsWithKey(change func(path string) error) {
	r.t.Helper()
	r.world.stop()
	if err := change(r.keyFile()); err != nil {
		r.t.Fatal(err)
	}
	r.start()
	r.reconnect()
}

// losesItsKey restarts the home with a key file that attn may not read, and returns why no bot starts and what makes
// the file readable again.
func (r *routineWorld) losesItsKey() (refusal string, readable func()) {
	r.t.Helper()
	if os.Geteuid() == 0 {
		r.t.Skip("root reads a file of any mode")
	}
	r.restartsWithKey(func(path string) error { return os.Chmod(path, 0) })
	return "attn cannot read its key for agent tools: open " + r.keyFile() + ": permission denied", func() {
		r.t.Helper()
		if err := os.Chmod(r.keyFile(), 0o600); err != nil {
			r.t.Fatal(err)
		}
	}
}

func (r *routineWorld) readKey() string {
	r.t.Helper()
	key, err := os.ReadFile(r.keyFile())
	if err != nil {
		r.t.Fatal(err)
	}
	return string(key)
}

func TestAKeyFileThatHoldsNoKeyIsReplacedAndABotStartsWithAttnsTools(t *testing.T) {
	for name, held := range map[string]string{"empty": "", "not hex": "damaged", "too short": "c0ffee"} {
		t.Run(name, func(t *testing.T) {
			r := newRoutineWorld(t)
			r.restartsWithKey(func(path string) error { return os.WriteFile(path, []byte(held), 0o600) })

			r.talk("which receipts came in?", "Two receipts.")
			bearer := agentCredential(t, r.world, "c."+string(r.bot.SessionID))
			if _, err := (agentToolsCaller{w: r.world, bearer: bearer}).connect(t); err != nil {
				t.Errorf("attn's tools refuse the bot's token, signed with the key now in the file: %v", err)
			}
			if log, err := os.ReadFile(filepath.Join(r.Dir, "daemon.log")); err != nil || !strings.Contains(string(log), "agent-key held no key, so attn replaced it with a new one") {
				t.Errorf("the daemon's log does not say that the key was replaced (read: %v)", err)
			}
		})
	}
}

func TestNoBotStartsWhileAttnCannotReadItsKeyAndItsMessageGoesOutOnContinueOnceTheFileIsReadable(t *testing.T) {
	r := newRoutineWorld(t)
	key := r.readKey()
	refusal, readable := r.losesItsKey()

	r.say(r.bot.SessionID, "which receipts came in?")
	r.awaitRow(r.bot.SessionID, func(row chatRow) bool {
		return row.Tag == "end" && row.NotStarted && row.Message == refusal
	})
	r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
	mark := len(r.app.Log())
	ordinary := acpChat(t, r.world, r.app, fakeagent.Claude, "find the flaky test")
	task := r.HeadlessTask()
	if task.Prompt != "find the flaky test" {
		t.Fatalf("the ordinary chat's agent was handed %q, want its first message", task.Prompt)
	}
	task.Answer("found it")
	turnEnded(r.app, ordinary, mark)

	readable()
	if now := r.readKey(); now != key {
		t.Fatal("attn replaced a key file that it could not read")
	}
	requireTalked(t, "continue", talkToChat(r.app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: r.bot.SessionID}))
	sent := r.HeadlessTask()
	if sent.Prompt != "which receipts came in?" {
		t.Fatalf("on continue the bot was handed %q, want the refused message", sent.Prompt)
	}
	sent.Answer("Two receipts.")
	r.awaitRow(r.bot.SessionID, func(row chatRow) bool { return row.Tag == "assistant" && row.Text == "Two receipts." })
	bearer := agentCredential(t, r.world, "c."+string(r.bot.SessionID))
	if _, err := (agentToolsCaller{w: r.world, bearer: bearer}).connect(t); err != nil {
		t.Errorf("attn's tools refuse the bot's token once the key is read: %v", err)
	}
	r.awaitState(r.bot.SessionID, protocol.SessionStateIdle)
}

func (r *routineWorld) retry(session protocol.SessionID) protocol.ChatResultMessage {
	r.t.Helper()
	r.request++
	id := "retry-" + strconv.Itoa(r.request)
	return talkToChat(r.app, id, protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: id, SessionID: session})
}

func (r *routineWorld) requireFailedStarts(step string, session protocol.SessionID, want ...string) {
	r.t.Helper()
	var shown []string
	for _, row := range r.rows(session) {
		if row.Tag == "end" && row.NotStarted {
			shown = append(shown, row.Message)
		}
	}
	if !slices.Equal(shown, want) {
		r.t.Fatalf("%s: the chat shows the failed starts %q, want %q", step, shown, want)
	}
}

func TestANewBotWhoseAgentDoesNotStartIsMadeAndWaitsForTheUserUntilARetryStartsIt(t *testing.T) {
	r := newRoutineWorld(t)
	refusal, readable := r.losesItsKey()

	quill := runBot[protocol.Bot](t, r.cli, "bot new", command.BotNewArgs{Name: "Quill"})
	if protocol.Deref(quill.StartError) != refusal {
		t.Errorf("bot new answers that the bot did not start for %q, want %q", protocol.Deref(quill.StartError), refusal)
	}
	if _, err := os.Stat(quill.Folder); err != nil {
		t.Errorf("the folder of the bot that did not start: %v", err)
	}
	r.requireFailedStarts("after bot new", quill.SessionID, refusal)
	r.awaitState(quill.SessionID, protocol.SessionStateWaitingInput)
	r.app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true})
	if made := outcomeOf(r.app, protocol.BotNewMessage{Cmd: protocol.CmdBotNew, RequestID: "app-new", Name: "Tally"}, "app-new"); made.Outcome != protocol.CommandOutcomeOk {
		t.Errorf("the app's bot_new = %+v, want ok for a bot whose agent did not start", made)
	}

	if again := r.retry(quill.SessionID); again.Success || !strings.Contains(protocol.Deref(again.Error), refusal) {
		t.Errorf("a retry that fails again = %+v, want refused with %q", again, refusal)
	}
	r.requireFailedStarts("after a retry that failed again", quill.SessionID, refusal)

	r.world.stop()
	r.start()
	r.reconnect()
	r.awaitState(quill.SessionID, protocol.SessionStateWaitingInput)
	r.requireFailedStarts("after a restart", quill.SessionID, refusal)

	readable()
	requireTalked(t, "a retry once the key is readable", r.retry(quill.SessionID))
	r.awaitState(quill.SessionID, protocol.SessionStateIdle)
	r.say(quill.SessionID, "what do you do?")
	task := r.HeadlessTask()
	if task.Prompt != "what do you do?" {
		t.Fatalf("after the retry the bot was handed %q, want the first message alone", task.Prompt)
	}
	task.Answer("I write.")
	r.awaitRow(quill.SessionID, func(row chatRow) bool { return row.Tag == "assistant" && row.Text == "I write." })
}

func TestAMessageStartsANewBotWhoseAgentDidNotStart(t *testing.T) {
	r := newRoutineWorld(t)
	_, readable := r.losesItsKey()
	quill := runBot[protocol.Bot](t, r.cli, "bot new", command.BotNewArgs{Name: "Quill"})
	r.awaitState(quill.SessionID, protocol.SessionStateWaitingInput)

	readable()
	r.say(quill.SessionID, "what do you do?")
	r.HeadlessTask().Answer("I write.")
	r.awaitState(quill.SessionID, protocol.SessionStateIdle)
}

func TestARoutinesRunFailsWithTheReasonWhileAttnCannotReadItsKeyAndRunsOnceTheFileIsReadable(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.talk("which receipts came in?", "Two receipts.")
	refusal, readable := r.losesItsKey()
	_ = r.cli.RunCommand("routine run", "", command.RoutineRunArgs{Bot: r.bot.ID, Routine: "Rent check"}, &protocol.RoutineRun{})
	line := "Rent check · " + r.dueClock(r.awaitOutcome(rent.ID, "failed")) + " · did not start: " + refusal
	r.awaitWaiting("after the run that could not start", "Two receipts.")
	if card := r.requireRunCards("after the run that could not start", line)[0]; !card.NotStarted || card.Error != refusal || card.Session != nil {
		t.Errorf("the card's subject is %+v, want a run that did not start with the error %q and no session", card, refusal)
	}

	readable()
	r.run("Rent check")
	started := r.HeadlessTask()
	r.awaitState(r.bot.SessionID, protocol.SessionStateIdle)
	r.report(r.chatOf(rent.ID), "Rent is due.")
	started.Answer("Done.")
	r.takesNote("Rent is due.")
}
