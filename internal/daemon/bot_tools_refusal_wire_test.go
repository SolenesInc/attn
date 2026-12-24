package daemon_test

import (
	"os"
	"path/filepath"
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

	r.refused("bot new", command.BotNewArgs{Name: "Quill"}, "", refusal)
	r.say(r.bot.SessionID, "which receipts came in?")
	r.awaitRow(r.bot.SessionID, func(row chatRow) bool {
		return row.Tag == "end" && row.NotStarted && row.Message == refusal
	})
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
	runBot[protocol.Bot](t, r.cli, "bot new", command.BotNewArgs{Name: "Quill"})
}

func TestARoutinesRunFailsWithTheReasonWhileAttnCannotReadItsKeyAndRunsOnceTheFileIsReadable(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.talk("which receipts came in?", "Two receipts.")
	refusal, readable := r.losesItsKey()
	_ = r.cli.RunCommand("routine run", "", command.RoutineRunArgs{Bot: r.bot.ID, Routine: "Rent check"}, &protocol.RoutineRun{})
	line := "Rent check · " + r.dueClock(r.awaitOutcome(rent.ID, "failed")) + " · did not start: " + refusal
	r.awaitOwed("after the run that could not start", "Two receipts.")
	if card := r.requireRunCards("after the run that could not start", line)[0]; !card.NotStarted || card.Error != refusal || card.Session != nil {
		t.Errorf("the card's subject is %+v, want a run that did not start with the error %q and no session", card, refusal)
	}

	readable()
	r.run("Rent check")
	r.HeadlessTask().Answer("Rent is due.")
	r.takesNote("Rent is due.")
}
