package main_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func crewRoster(t *testing.T, s *testworld.Stack) map[string]protocol.CrewMember {
	t.Helper()
	var members []protocol.CrewMember
	s.Attn("crew", "list", "--json").JSON(t, &members)
	roster := map[string]protocol.CrewMember{}
	for _, member := range members {
		roster[member.ID] = member
	}
	return roster
}

func requireStdout(t *testing.T, got testworld.Result, want ...string) {
	t.Helper()
	if got.Code != 0 {
		t.Fatalf("exited %d: %s", got.Code, got.Stderr)
	}
	requireLines(t, "stdout", got.Stdout, want...)
}

func giveMemberClaude(t *testing.T, s *testworld.Stack, member string) {
	t.Helper()
	if set := s.Attn("crew", "set", member, "--agent", "claude"); set.Code != 0 {
		t.Fatal(set)
	}
}

func writeCharter(t *testing.T, s *testworld.Stack, name string) {
	t.Helper()
	home := filepath.Join(s.Dir, "crew", name)
	if err := os.MkdirAll(home, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home, "CHARTER.md"), []byte("# "+name+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestAClearedMemberKeepsItsDayAcrossADaemonCrash(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	requireRefusals(t, s, []argvRefusal{
		{args: []string{"crew", "prime", "extra"}, want: "takes no arguments"},
	})
	writeCharter(t, s, "keel")
	s.Start()
	s.App()
	giveMemberClaude(t, s, "Keel")
	var wake protocol.CrewStartResult
	s.Attn("crew", "start", "Keel", "--json").JSON(t, &wake)
	day := s.Launched(string(wake.SessionID))
	day.Prompted()
	day.Reply("Ready. <!-- attn:state=idle -->")
	s.Stop()

	s.StartCrashingAt("succession-committed")
	app := s.App()
	terminal := app.Terminal(string(wake.SessionID))
	app.TypeLine(string(wake.SessionID), "/clear")
	if got := day.Prompted(); got != "/clear" {
		t.Fatalf("clear = %q", got)
	}
	s.AwaitCrash()
	s.Start()
	recovered := s.App()
	var next protocol.Session
	for _, session := range recovered.Initial.Sessions {
		if protocol.Deref(session.Succeeds) == wake.SessionID {
			next = session
		}
	}
	if next.ID == "" || protocol.Deref(next.CrewMember) != "keel" || next.Label != "Keel" {
		t.Fatalf("successor after the crash = %+v", next)
	}
	if bound := protocol.Deref(crewRoster(t, s)["keel"].BindingSession); bound != next.ID {
		t.Fatalf("keel is bound to %q, want the successor %s", bound, next.ID)
	}

	requireStdout(t, s.Run(testworld.Invocation{Args: []string{"crew", "prime"}, Terminal: terminal}), "You are **Keel**")
	requireFailure(t, s.Attn("crew", "prime"), "crew prime: ", "this session is not a crew member's")
	var again protocol.CrewStartResult
	s.Attn("crew", "start", "Keel", "--json").JSON(t, &again)
	if !again.AlreadyInSession || again.SessionID != next.ID {
		t.Fatalf("wake after the clear = %+v, want the successor %s", again, next.ID)
	}
	requireStdout(t, s.Attn("crew", "retire", "Keel"), "Keel is retired.", "Asked Keel in session "+shortID(next.ID))
}

func TestACrewMemberTakesItsIconFromAnSVGFileGivenToTheCLI(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	drawing := filepath.Join(t.TempDir(), "owl.svg")
	if err := os.WriteFile(drawing, []byte(`<svg viewBox="0 0 8 8"><circle cx="4" cy="4" r="3"/></svg>`), 0o600); err != nil {
		t.Fatal(err)
	}
	requireStdout(t, s.Attn("crew", "create", "Fern", "--agent", "claude"))
	if got := s.Attn("crew", "set", "fern", "--icon-svg", drawing); got.Code != 0 {
		t.Fatalf("crew set --icon-svg exited %d: %s", got.Code, got.Stderr)
	}
	if svg := protocol.Deref(crewRoster(t, s)["fern"].IconSvg); !strings.Contains(svg, `<circle cx="4" cy="4" r="3">`) {
		t.Errorf("Fern's drawing after --icon-svg = %q, want the file's circle", svg)
	}
}
