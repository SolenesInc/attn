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

func crewRow(t *testing.T, table, name string) string {
	t.Helper()
	for _, line := range strings.Split(table, "\n") {
		if strings.HasPrefix(line, name+" ") {
			return line
		}
	}
	t.Fatalf("no row for %s:\n%s", name, table)
	return ""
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

func TestCrewNamesResolveInTheCallersProfile(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	writeCharter(t, s, "keel")
	s.Start()
	app := s.App()
	home := app.SelectedProfile()
	giveMemberClaude(t, s, "Keel")
	requireStdout(t, s.Attn("crew", "start", "Keel"), "Keel is in session")
	created := testworld.Request(app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "side", Name: "Side"}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "side" })
	if !created.Success {
		t.Fatalf("create Side: %+v", created)
	}
	if unscoped := s.Attn("agent", "peek", "Keel"); unscoped.Code == 0 || !strings.Contains(unscoped.Stderr, "choose --profile") {
		t.Fatalf("peek with two profiles and no caller: %+v", unscoped)
	}
	requireStdout(t, s.Attn("agent", "peek", "Keel", "--profile", home), "crew member: this session is Keel today")

	homeCaller := s.Spawn(app, fakeagent.Claude, s.Path("home"))
	sideApp := s.AppOn(created.Profile.ID)
	sideCaller := s.Spawn(sideApp, fakeagent.Claude, s.Path("side"))
	asCaller := func(caller string, peer *testworld.Peer, args ...string) testworld.Result {
		return s.Run(testworld.Invocation{Args: args, Terminal: peer.Terminal(caller)})
	}
	requireStdout(t, asCaller(homeCaller, app, "agent", "peek", "keel"), "crew member: this session is Keel today")
	if peek := asCaller(sideCaller, sideApp, "agent", "peek", "Keel"); peek.Code == 0 || !strings.Contains(peek.Stderr, "no session or crew member matches") {
		t.Fatalf("peek of another profile's member: %+v", peek)
	}
	if wake := asCaller(sideCaller, sideApp, "crew", "start", "Keel"); wake.Code == 0 || !strings.Contains(wake.Stderr, `no crew member named "Keel" in profile "Side"`) {
		t.Fatalf("wake of another profile's member: %+v", wake)
	}
	list := asCaller(sideCaller, sideApp, "crew", "list")
	if list.Code != 0 || strings.Contains(list.Stdout, "Keel") {
		t.Fatalf("Side roster lists another profile's member: %+v", list)
	}
	if row := crewRow(t, list.Stdout, "Chief"); !strings.Contains(row, "Side ›") {
		t.Fatalf("Side roster's Chief row = %q, want Side's own Chief", row)
	}
}

func TestCrewSetHomeRepointsFromTheCallersFolder(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	writeCharter(t, s, "keel")
	s.Start()
	var moved protocol.CrewMoveHomeResult
	s.Attn("crew", "move-home", "Keel", "--json").JSON(t, &moved)
	tidied := s.Path("tidied")
	if err := os.MkdirAll(tidied, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(moved.Member.HomeDir, filepath.Join(tidied, "old-keel")); err != nil {
		t.Fatal(err)
	}
	refused := s.Run(testworld.Invocation{Args: []string{"crew", "set", "Keel", "--home", "."}, Dir: tidied})
	if refused.Code != 1 || !strings.Contains(refused.Stderr, tidied+" has no CHARTER.md") {
		t.Fatalf("--home at a folder without a charter: %+v", refused)
	}
	set := s.Run(testworld.Invocation{Args: []string{"crew", "set", "Keel", "--home", "old-keel"}, Dir: tidied})
	requireStdout(t, set, "home: "+filepath.Join(tidied, "keel"))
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

func TestCrewCreateRetireAndRestoreCommands(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	requireRefusals(t, s, []argvRefusal{
		{args: []string{"crew", "create"}, want: "takes 1 argument (name), got none"},
		{args: []string{"crew", "create", "Keel", "extra"}, want: `takes 1 argument (name), got 2: "Keel" "extra"`},
		{args: []string{"crew", "retire"}, want: "takes 1 argument (member), got none"},
		{args: []string{"crew", "restore", "Keel", "extra"}, want: `takes 1 argument (member), got 2: "Keel" "extra"`},
	})
	s.Start()
	requireStdout(t, s.Attn("crew", "create", "Keel", "--agent", "claude"), "Keel joined profile", "with key member:keel.", "home: "+filepath.Join(s.Dir, "notebook", "crew", "keel"), "attn crew start Keel")
	var created protocol.CrewMember
	s.Attn("crew", "create", "Trellis", "--agent", "claude", "--json").JSON(t, &created)
	if created.ID != "trellis" || created.Name != "Trellis" {
		t.Fatalf("created = %+v", created)
	}
	requireFailure(t, s.Attn("crew", "create", "keel", "--agent", "claude"), "crew create: ", "Keel already exists")

	requireStdout(t, s.Attn("crew", "retire", "Keel"), "Keel is retired.", "released seeds: -", "removed watches: 0", "closed asks: -", "unread mail kept: 0", "attn crew restore Keel")
	requireStdout(t, s.Attn("crew", "retire", "Keel"), "Keel was already retired.")
	if roster := crewRoster(t, s); len(roster) != 2 || roster["chief"].ID == "" || roster["trellis"].ID == "" {
		t.Fatalf("list without --all = %+v, want the Chief and Trellis", roster)
	}
	if row := crewRow(t, s.Attn("crew", "list", "--all").Stdout, "Keel"); !strings.Contains(row, "retired") {
		t.Fatalf("retired row = %q", row)
	}
	requireFailure(t, s.Attn("crew", "start", "Keel"), "crew start: ", "Keel is retired")
	requireFailure(t, s.Attn("crew", "create", "Keel", "--agent", "claude"), "crew create: ", "Keel is retired", "attn crew restore Keel")
	requireStdout(t, s.Attn("crew", "restore", "Keel"), "Keel is back.")
	requireStdout(t, s.Attn("crew", "restore", "Keel"), "Keel was not retired; nothing changed.")

	var retired protocol.CrewRetireResult
	s.Attn("crew", "retire", "Keel", "--json").JSON(t, &retired)
	if !retired.Member.Retired || retired.AlreadyRetired {
		t.Fatalf("retirement JSON = %+v", retired)
	}
	var restored protocol.CrewRestoreResult
	s.Attn("crew", "restore", "Keel", "--json").JSON(t, &restored)
	if restored.Member.Retired || restored.AlreadyActive {
		t.Fatalf("restore JSON = %+v", restored)
	}
}
