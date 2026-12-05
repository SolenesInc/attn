package main_test

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestRoutedStartsSpreadOverTheMachinesCloneWhereTheyLandAndFollowAPin(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	north, south := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	serveForgeAt(t, home, home.Path("forge"), "acme/calc")
	forgeConfig := home.Vars[len(home.Vars)-2]
	north.Vars = append(north.Vars, forgeConfig, "LC_ALL=C")
	south.Vars = append(south.Vars, forgeConfig, "LC_ALL=C")
	pair := testworld.PrepareOutpostPair(t, home, north)
	home.Start()
	north.Start()
	south.Start()
	requireStdout(t, home.Attn("settings", "set", "repository_resolver_enabled", "true"), "repository_resolver_enabled = true")
	for _, machine := range []*testworld.Stack{home, north, south} {
		projects := machine.Path("projects")
		requireStdout(t, machine.Attn("settings", "set", "projects_directory", projects), "projects_directory = "+projects)
	}
	pair.Connect()
	southHost := pair.Enroll("south", "south", south)
	app := pair.App
	awaitMachineNotebook(t, app, pair.Host, protocol.OutpostNotebookStateInSync)
	awaitMachineNotebook(t, app, southHost, protocol.OutpostNotebookStateInSync)
	projectsOf := map[string]string{"": home.Path("projects"), pair.Host: north.Path("projects"), southHost: south.Path("projects")}
	names := map[string]string{"": "home", pair.Host: "outpost", southHost: "south"}

	home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), home.Path("busy"))
	startIn := func(why, clone string, opts ...func(*protocol.SpawnSessionMessage)) string {
		t.Helper()
		id := protocol.SessionID(uuid.NewString())
		msg := protocol.SpawnSessionMessage{
			Cmd: protocol.CmdSpawnSession, ID: id, Agent: string(fakeagent.Claude), ProfileID: app.SelectedProfile(),
			Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30, Repository: protocol.Ptr("example.test/acme/calc"),
		}
		for _, opt := range opts {
			opt(&msg)
		}
		result := testworld.Request(app, msg, protocol.EventSpawnResult, func(r protocol.SpawnResultMessage) bool { return r.ID == id })
		if !result.Success {
			t.Fatalf("%s: the routed start was refused: %s", why, protocol.Deref(result.Error))
		}
		started := testworld.AwaitSession(app, string(id), func(s protocol.Session) bool {
			return s.Launch == nil || strings.Contains(launchSteps(s.Launch), "failed")
		})
		host := protocol.Deref(started.Host)
		if want := filepath.Join(projectsOf[host], clone); started.Launch != nil || started.Directory != want || started.Label != clone {
			t.Fatalf("%s: the start on %s = %q in %s, launch %s; want it launched in %s", why, names[host], started.Label, started.Directory, launchSteps(started.Launch), want)
		}
		return host
	}
	start := func(why string) string {
		t.Helper()
		return startIn(why, "calc")
	}

	first := start("with an agent at the home")
	if first == "" {
		t.Fatalf("the first start went to the home, which runs an agent; want an idle outpost")
	}
	second := start("with an agent at the home and on " + names[first])
	if second == "" || second == first {
		t.Fatalf("the second start went to %s; want the other idle outpost", names[second])
	}

	pin := testworld.Request(app, protocol.RepositoryPinMessage{Cmd: protocol.CmdRepositoryPin, RequestID: "pin", Identity: "example.test/acme/calc", Machine: protocol.Ptr(names[first])},
		protocol.EventRepositoryChoiceResult, func(r protocol.RepositoryChoiceResultMessage) bool { return r.RequestID == "pin" })
	if !pin.Success {
		t.Fatalf("pinning calc to %s: %s", names[first], protocol.Deref(pin.Error))
	}
	start("with every machine running one agent")
	if pinned := start("with calc pinned to " + names[first] + ", which runs the most agents"); pinned != first {
		t.Errorf("a start of calc pinned to %s went to %s", names[first], names[pinned])
	}

	alternate := filepath.Join(projectsOf[second], "calc-alternate")
	clone := exec.Command("git", "clone", "-q", "https://example.test/acme/calc.git", alternate)
	clone.Env = append(os.Environ(), forgeConfig)
	if out, err := clone.CombinedOutput(); err != nil {
		t.Fatalf("cloning calc again on %s: %v: %s", names[second], err, out)
	}
	byDefault := testworld.Request(app, protocol.RepositoryDefaultCloneMessage{Cmd: protocol.CmdRepositoryDefaultClone, RequestID: "default", Identity: "example.test/acme/calc", Machine: names[second], Path: protocol.Ptr(alternate)},
		protocol.EventRepositoryChoiceResult, func(r protocol.RepositoryChoiceResultMessage) bool { return r.RequestID == "default" })
	if !byDefault.Success {
		t.Fatalf("making %s the default clone on %s: %s", alternate, names[second], protocol.Deref(byDefault.Error))
	}
	startIn("on "+names[second]+", whose default clone is not its most used", "calc-alternate", func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(second) })

	delegated, err := home.Client().Delegate(protocol.DelegateMessage{
		Cmd: protocol.CmdDelegate, RequestID: "pinned-delegation", Repo: protocol.Ptr("acme/calc"), Agent: protocol.Ptr("claude"),
		Checkout:   &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindNewWorktree, Branch: "feat/pinned", From: protocol.Ptr("main")},
		Assignment: protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr("Work on calc")},
	})
	if err != nil {
		t.Fatalf("delegating acme/calc with no host: %v", err)
	}
	if placed := delegated.Repository; placed == nil || placed.Host != first || placed.Path != filepath.Join(projectsOf[first], "calc") || protocol.Deref(placed.PinnedTo) != names[first] {
		t.Errorf("the delegation of the pinned calc = %+v; want it from %s's clone, naming the pin", placed, names[first])
	}
}

func launchSteps(launch *protocol.SessionLaunch) string {
	if launch == nil {
		return "done"
	}
	shape := []string{}
	for _, step := range launch.Steps {
		shape = append(shape, string(step.Kind)+":"+string(step.State)+" "+protocol.Deref(step.Error))
	}
	return strings.Join(shape, "; ")
}
