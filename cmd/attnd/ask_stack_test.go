package main_test

import (
	"regexp"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAgentAsksAndTheAskSurvivesADaemonRestartUntilWithdrawnThenAsksAboutASeedItTends(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	enableAsks(t, app)
	session := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
	s.Launched(session)
	inSession := func(stdin string, args ...string) testworld.Result {
		t.Helper()
		return s.Run(testworld.Invocation{Args: args, Session: session, Stdin: stdin})
	}

	asked := inSession(":::question\nWhich store keeps the cache?\n- [ ] Postgres\n- [ ] Redis\n:::\n", "ask")
	line := regexp.MustCompile(`^Asked (a-[0-9a-z]{6}): "Which store keeps the cache\?"\. attn types the answer into this conversation as the user's message\.\n$`).FindStringSubmatch(asked.Stdout)
	if asked.Code != 0 || line == nil {
		t.Fatalf("attn ask exited %d with stdout %q and stderr %q", asked.Code, asked.Stdout, asked.Stderr)
	}
	id := line[1]
	if listed := inSession("", "ask", "list"); listed.Code != 0 || listed.Stdout != id+"  Which store keeps the cache?\n" {
		t.Errorf("attn ask list exited %d and printed %q", listed.Code, listed.Stdout)
	}
	s.Stop()
	s.Start()
	if listed := inSession("", "ask", "list"); listed.Code != 0 || listed.Stdout != id+"  Which store keeps the cache?\n" {
		t.Errorf("after a daemon restart, attn ask list exited %d and printed %q, stderr %q", listed.Code, listed.Stdout, listed.Stderr)
	}
	refused(t, inSession(":::question\nWhich?\n", "ask"), 1, "ask: line 1: question block has no closing :::")
	refused(t, inSession("", "ask"), 1, "ask: pipe the markdown on stdin, or pass --file")

	if withdrawn := inSession("", "ask", "close", id, "--session", session); withdrawn.Code != 0 || withdrawn.Stdout != "Withdrew "+id+".\n" {
		t.Errorf("attn ask close exited %d and printed %q, stderr %q", withdrawn.Code, withdrawn.Stdout, withdrawn.Stderr)
	}
	refused(t, inSession("", "ask", "close", id), 1, "ask close: "+id+" is not an open ask of this session")
	if listed := inSession("", "ask", "list"); listed.Stdout != "No open asks.\n" {
		t.Errorf("after withdrawing, attn ask list printed %q", listed.Stdout)
	}

	var tended, untended protocol.Seed
	inSession("", "seed", "plant", "Pick the cache store", "--json").JSON(t, &tended)
	inSession("", "seed", "plant", "Tune the queue", "--json").JSON(t, &untended)
	if tend := inSession("", "seed", "tend", tended.ID); tend.Code != 0 {
		t.Fatalf("attn seed tend exited %d: %s", tend.Code, tend.Stderr)
	}
	question := ":::question\nWhich store keeps the cache?\n- [ ] Postgres\n- [ ] Redis\n:::\n"
	aboutSeed := inSession(question, "ask", "--seed", tended.StepSlug)
	seedLine := regexp.MustCompile(`^Asked (a-[0-9a-z]{6}) about pick-cache-store: "Which store keeps the cache\?"\. End your turn: your session stays open so the user can find you, and attn types the answer into this conversation\. The seed cannot be harvested until the user answers\.\n$`).FindStringSubmatch(aboutSeed.Stdout)
	if aboutSeed.Code != 0 || seedLine == nil {
		t.Fatalf("attn ask --seed exited %d with stdout %q and stderr %q", aboutSeed.Code, aboutSeed.Stdout, aboutSeed.Stderr)
	}
	if listed := inSession("", "ask", "list"); listed.Code != 0 || listed.Stdout != seedLine[1]+"  pick-cache-store  Which store keeps the cache?\n" {
		t.Errorf("attn ask list exited %d and printed %q", listed.Code, listed.Stdout)
	}
	refused(t, inSession(question, "ask", "--seed", untended.ID), 1, "ask: nobody is tending "+untended.ID)

	news := "The cache moved to Postgres. Nothing to decide.\n"
	refused(t, inSession(news, "ask"), 2, "If you only want to inform them, use `attn tell`")
	refused(t, inSession(question, "tell"), 2, "To ask them something, use `attn ask`")
	told := inSession(news, "tell", "--seed", tended.ID)
	toldLine := regexp.MustCompile(`^Told the user in (a-[0-9a-z]{6}) about pick-cache-store: "The cache moved to Postgres\. Nothing to decide\."\. It needs no answer\. If the user writes back, attn types it into this conversation\.\n$`).FindStringSubmatch(told.Stdout)
	if told.Code != 0 || toldLine == nil {
		t.Fatalf("attn tell exited %d with stdout %q and stderr %q", told.Code, told.Stdout, told.Stderr)
	}
	if listed := inSession("", "ask", "list"); !strings.Contains(listed.Stdout, toldLine[1]+"  pick-cache-store  The cache moved to Postgres. Nothing to decide.  · needs no answer\n") {
		t.Errorf("attn ask list printed %q, want it to say that %s needs no answer", listed.Stdout, toldLine[1])
	}
	if dismissed := testworld.Request(s.App(), protocol.AskDismissMessage{Cmd: protocol.CmdAskDismiss, RequestID: "read", AskID: toldLine[1]},
		protocol.EventAskDismissResult, func(m protocol.AskDismissResultMessage) bool { return m.RequestID == "read" }); !dismissed.Success {
		t.Fatalf("dismissing %s failed: %s", toldLine[1], protocol.Deref(dismissed.Error))
	}
	if shown := inSession("", "ask", "show", toldLine[1]); shown.Code != 0 || !strings.Contains(shown.Stdout, "\nclosed ") || !strings.HasSuffix(shown.Stdout, "without a reply. It answers and approves nothing.\n") {
		t.Errorf("attn ask show of a dismissed ask exited %d and printed %q, stderr %q", shown.Code, shown.Stdout, shown.Stderr)
	}
	if help := s.Attn("ask", "--help"); help.Code != 0 || !strings.Contains(help.Stdout, ":::question-multi") {
		t.Errorf("attn ask --help exited %d and printed %q", help.Code, help.Stdout)
	}
}

func enableAsks(t *testing.T, app *testworld.Peer) {
	t.Helper()
	enabled := testworld.Request(app, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: "asks_enabled", Value: "true", RequestID: protocol.Ptr("asks")},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == "asks" })
	if !protocol.Deref(enabled.Success) {
		t.Fatalf("turn asks on: %s", protocol.Deref(enabled.Error))
	}
}
