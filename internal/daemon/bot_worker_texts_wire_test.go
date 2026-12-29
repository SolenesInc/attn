package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// workersTexts are what each kind of agent reads about starting others.
func workersTexts(t *testing.T, b protocol.Bot) map[string]string {
	t.Helper()
	rules, _, _ := strings.Cut(approvedText(t, "agents/delegation-boundary"), "{{")
	return map[string]string{
		"a bot in its own chat": strings.ReplaceAll(approvedText(t, "bot-chats/bot-workers"), "{{folder}}", b.Folder),
		"a routine's run":       strings.ReplaceAll(approvedText(t, "bot-routines/workers"), "{{folder}}", b.Folder),
		"any other agent":       rules,
	}
}

func workerIdentity(t *testing.T, b protocol.Bot) string {
	t.Helper()
	return strings.NewReplacer("{{bot}}", b.Name, "{{folder}}", b.Folder).Replace(approvedText(t, "bot-workers/worker"))
}

func TestABotItsRoutinesAndOtherAgentsEachReadTheirOwnRulesForStartingWorkersAndNoOthers(t *testing.T) {
	r := newRoutineWorld(t)
	reads := func(kind, read string) {
		t.Helper()
		for of, text := range workersTexts(t, r.bot) {
			if strings.Contains(read, text) != (of == kind) {
				t.Errorf("%s reads %q, want it to hold the text of %s: %v", kind, read, of, of == kind)
			}
		}
	}
	readsOfBots := func(kind, read string, ownChat bool) {
		t.Helper()
		if strings.Contains(read, approvedText(t, "bot-chats/other-bots")) != ownChat {
			t.Errorf("%s reads %q, want it to hold the rules for writing to other bots: %v", kind, read, ownChat)
		}
		if strings.Contains(read, approvedText(t, "agents/agent-trust")) {
			t.Errorf("%s reads %q, want it without the rules that other agents have for messages", kind, read)
		}
	}
	inChat := botReads(t, r.world, r.app, fakeagent.Claude, string(r.bot.SessionID), "words-1", "")
	reads("a bot in its own chat", inChat)
	readsOfBots("a bot in its own chat", inChat, true)
	r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	run := r.HeadlessTask()
	run.Answer("")
	reads("a routine's run", run.Instructions)
	readsOfBots("a routine's run", run.Instructions, false)
	reads("any other agent", botReads(t, r.world, r.app, fakeagent.Claude, chatAtRest(t, r.world, r.app, fakeagent.Claude), "words-2", ""))
	terminal, _ := flagValue(r.Launched(r.Spawn(r.app, fakeagent.Claude, r.Path("shell"))).Argv, "--append-system-prompt")
	reads("any other agent", terminal)
}

func TestAWorkersOpeningStartsWithTheBotItWorksForAndNoOtherDelegatesDoes(t *testing.T) {
	b := newWorkerWorld(t)
	opening := func(dispatcher, task string) (session, read string) {
		t.Helper()
		launched := b.NextLaunch()
		session = b.starts(dispatcher, task, protocol.SessionKindTerminal)
		agent := launched()
		return session, agent.Prompted()
	}
	first, read := opening(string(b.bot.SessionID), "Migrate the first table")
	_, below := opening(first, "Check the second table")
	for _, read := range []string{read, below} {
		if !strings.HasPrefix(read, workerIdentity(t, b.bot)+"\n\nYour assignment is ") {
			t.Errorf("a worker's opening is %q, want it to start with %q and then its assignment", read, workerIdentity(t, b.bot))
		}
	}

	plain := b.Spawn(b.app, fakeagent.Claude, b.Path("plain"))
	b.Launched(plain)
	testworld.AwaitSession(b.app, plain, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if _, read := opening(plain, "Port the client"); !strings.HasPrefix(read, "Your assignment is ") || strings.Contains(read, "one of the user's bots") {
		t.Errorf("the opening of a delegate that no bot started is %q, want it to start with its assignment and name no bot", read)
	}
}
