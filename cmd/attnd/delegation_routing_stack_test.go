package main_test

import (
	"encoding/json"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func strainedMachine(t *testing.T) string {
	t.Helper()
	none, waiting := 0.0, 31.0
	described, err := json.Marshal(machinevitals.Vitals{
		Capacity:        machinevitals.Capacity{Cores: 4, Memory: 64_000_000_000},
		MemoryAvailable: 32_000_000_000,
		Pressure:        machinevitals.Pressure{CPU: &none, Memory: &waiting, IO: &none},
	})
	if err != nil {
		t.Fatal(err)
	}
	return machinevitals.EnvVitals + "=" + string(described)
}

func TestAutoRoutingSendsADelegationToTheLeastBusyMachineThatCanTakeItAndSaysWhy(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	north, south := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	serveForgeAt(t, home, home.Path("forge"), "acme/calc")
	forgeConfig := home.Vars[len(home.Vars)-2]
	north.Vars = append(north.Vars, forgeConfig, "LC_ALL=C")
	south.Vars = append(south.Vars, forgeConfig, "LC_ALL=C", strainedMachine(t))
	pair := testworld.PrepareOutpostPair(t, home, north)
	home.Start()
	north.Start()
	south.Start()
	for _, machine := range []*testworld.Stack{home, north, south} {
		projects := machine.Path("projects")
		requireStdout(t, machine.Attn("settings", "set", "projects_directory", projects), "projects_directory = "+projects)
	}
	pair.Connect()
	southHost := pair.Enroll("south", "south", south)
	app := pair.App
	awaitMachineNotebook(t, app, pair.Host, protocol.OutpostNotebookStateInSync)
	awaitMachineNotebook(t, app, southHost, protocol.OutpostNotebookStateInSync)
	home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), home.Path("busy"))

	delegate := func(why, branch string) protocol.DelegateResult {
		t.Helper()
		delegated, err := home.Client().Delegate(protocol.DelegateMessage{
			Cmd: protocol.CmdDelegate, RequestID: branch, Repo: protocol.Ptr("example.test/acme/calc"), Agent: protocol.Ptr("claude"),
			Checkout:   &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindNewWorktree, Branch: branch, From: protocol.Ptr("main")},
			Assignment: protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr("Work on calc")},
		})
		if err != nil {
			t.Fatalf("%s: delegating acme/calc: %v", why, err)
		}
		if delegated.Routing == nil || delegated.Repository == nil {
			t.Fatalf("%s: the delegation names no routing or repository: %+v", why, delegated)
		}
		t.Logf("%s: %s, %s", why, delegated.Routing.Machine, delegated.Routing.Reason)
		return *delegated
	}
	says := func(why string, delegated protocol.DelegateResult, host, machine string, reasons ...string) {
		t.Helper()
		route := delegated.Routing
		if delegated.Repository.Host != host || route.Machine != machine || route.Routing != "auto" || route.From != protocol.DelegationRouteSourceSetting {
			t.Errorf("%s: the delegation went to %s (%+v); want %s by the setting's auto", why, delegated.Repository.Host, route, machine)
		}
		for _, reason := range reasons {
			if !strings.Contains(route.Reason, reason) {
				t.Errorf("%s: the reason %q does not say %q", why, route.Reason, reason)
			}
		}
	}

	stays := delegate("with no routing set and an idle outpost", "feat/stays")
	if stays.Repository.Host == pair.Host || stays.Repository.Host == southHost || stays.Routing.Routing != "here" || stays.Routing.From != protocol.DelegationRouteSourceSetting {
		t.Errorf("with no routing set, the delegation went to %s (%+v); want it to stay on the home", stays.Repository.Host, stays.Routing)
	}

	requireStdout(t, home.Attn("settings", "set", "delegation.routing", "auto"), "delegation.routing = auto")
	first := delegate("with two agents at the home and south strained", "feat/first")
	says("with two agents at the home and south strained", first, pair.Host, "outpost", "delegation.routing auto: 0 agents on 4 cores", "has 2 agents on 4 cores", "south is strained")
	if want := filepath.Join(north.Path("projects"), "calc"); first.Repository.Path != want || first.Repository.ClonedFrom == nil {
		t.Errorf("the first delegation used %s, cloned from %q; want calc cloned into the outpost's projects folder %s", first.Repository.Path, protocol.Deref(first.Repository.ClonedFrom), want)
	}

	pair.Disconnect()
	lost := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Outposts, func(o protocol.OutpostInfo) bool {
			return o.ID == pair.Host && o.State != protocol.OutpostStateConnected
		})
	})
	second := delegate("with the outpost out of reach and south strained", "feat/second")
	homeName := protocol.Deref(lost.HomeName)
	if second.Repository.Host == pair.Host || second.Repository.Host == southHost {
		t.Errorf("with the outpost out of reach and south strained, the delegation went to %s; want the home", second.Repository.Host)
	}
	says("with the outpost out of reach and south strained", second, second.Repository.Host, homeName, "south is strained", "outpost is unreachable")
}
