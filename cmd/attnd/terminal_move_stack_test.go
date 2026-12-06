package main_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestTerminalOpenCreatesOnlyTheExplicitNumberedDesktop(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Vars = append(s.Vars, "SHELL=/bin/bash")
	s.Start()
	app := s.App()
	caller := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
	s.Launched(caller)
	run := func(args ...string) testworld.Result {
		return s.Run(testworld.Invocation{Session: caller, Args: append([]string{"terminal"}, args...)})
	}
	var shell protocol.TerminalOpenResult
	run("open", "--desktop", "8", "--json").JSON(t, &shell)
	if !strings.HasSuffix(shell.DesktopID, "/desktop_8") {
		t.Fatalf("opened on %s, want numbered desktop 8", shell.DesktopID)
	}
	for _, args := range [][]string{{"ls", "--desktop", "9"}, {"send", string(shell.TerminalID), "--text", "never typed", "--desktop", "9"}} {
		got := run(args...)
		if got.Code != 1 || !strings.Contains(got.Stderr, "no desktop holds shortcut 9") || !strings.Contains(got.Stderr, "8 ") {
			t.Fatalf("missing desktop must be refused with a desktop list: %v: %+v", args, got)
		}
	}
	t.Logf("open created desktop 8 for terminal %s; ls and send refused missing desktop 9", shell.TerminalID)
}
