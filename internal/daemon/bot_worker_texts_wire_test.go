package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func workersSection(t *testing.T, b protocol.Bot) string {
	t.Helper()
	return strings.ReplaceAll(approvedText(t, "bot-chats/bot-workers"), "{{folder}}", b.Folder)
}

func workerIdentity(t *testing.T, b protocol.Bot) string {
	t.Helper()
	return strings.NewReplacer("{{bot}}", b.Name, "{{folder}}", b.Folder).Replace(approvedText(t, "bot-workers/worker"))
}

func TestOnlyABotsOwnChatReadsToStartWorkersUnaskedInPlaceOfTheDelegationRulesOfEveryAgent(t *testing.T) {
	r := newRoutineWorld(t)
	reads := func(who, read string, own bool) {
		t.Helper()
		if strings.Contains(read, workersSection(t, r.bot)) != own {
			t.Errorf("%s reads %q, want the section on workers: %v", who, read, own)
		}
		for _, rule := range strings.Split(approvedText(t, "agents/delegation-boundary"), "\n\n") {
			rule, _, _ = strings.Cut(rule, "{{")
			if strings.Contains(read, rule) == own {
				t.Errorf("%s reads %q, want the rule %q: %v", who, read, rule, !own)
			}
		}
	}
	reads("a bot in its own chat", botReads(t, r.world, r.app, fakeagent.Claude, string(r.bot.SessionID), "words-1", ""), true)
	r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	run := r.HeadlessTask()
	run.Answer("")
	reads("a routine run", run.Instructions, false)
	reads("a chat that is no bot's", botReads(t, r.world, r.app, fakeagent.Claude, chatAtRest(t, r.world, r.app, fakeagent.Claude), "words-2", ""), false)
	terminal, _ := flagValue(r.Launched(r.Spawn(r.app, fakeagent.Claude, r.Path("shell"))).Argv, "--append-system-prompt")
	reads("an agent in a terminal", terminal, false)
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
