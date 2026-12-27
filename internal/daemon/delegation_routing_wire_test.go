package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func routingOn(t *testing.T, app *testworld.Peer) {
	t.Helper()
	setSetting(t, app, "repository_resolver_enabled", "true")
	setSetting(t, app, "delegation_routing_enabled", "true")
}

func setRouting(t *testing.T, app *testworld.Peer, session, routing string) {
	t.Helper()
	id := uuid.NewString()
	msg := protocol.SetSessionRoutingMessage{Cmd: protocol.CmdSetSessionRouting, RequestID: id, SessionID: protocol.SessionID(session)}
	if routing != "" {
		msg.Routing = protocol.Ptr(routing)
	}
	if result := testworld.Request(app, msg, protocol.EventRoutingResult, func(r protocol.RoutingResultMessage) bool { return r.RequestID == id }); !result.Success {
		t.Fatalf("routing %s to %q: %s", session, routing, protocol.Deref(result.Error))
	}
}

func TestADelegationFollowsItsCallThenItsChainThenTheHomesRouting(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	routingOn(t, app)
	setSetting(t, app, "delegation.routing", "auto")
	top, _, _ := w.RequestSpawn(app, fakeagent.Codex, w.Path("top"))
	if !top.Success {
		t.Fatalf("spawn the top of the chain: %s", protocol.Deref(top.Error))
	}
	w.Launched(string(top.ID))
	cwd := w.Path("dispatch")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	middle := gardenDispatchDelegate(t, w, cli, string(top.ID), cwd, "Orchestrate the sync")
	leaf := gardenDispatchDelegate(t, w, cli, middle, cwd, "Build the push")

	routedFrom := func(why, source, host string, want protocol.DelegationRoute) string {
		t.Helper()
		w.SetCodexFolderTrust(cwd, "trusted")
		request := delegateFrom(source, cwd, why, fakeagent.Codex)
		if host != "" {
			request.Host = protocol.Ptr(host)
		}
		delegated, err := cli.Delegate(request)
		if err != nil {
			t.Fatalf("%s: %v", why, err)
		}
		got := protocol.Deref(delegated.Routing)
		if got.Routing != want.Routing || got.From != want.From || got.Machine == "" || delegated.Repository != nil {
			t.Errorf("%s: the delegation was routed by %+v; want routing %s from the %s, on the caller's machine", why, got, want.Routing, want.From)
		}
		return string(delegated.SessionID)
	}
	mark := 0
	routeAt := func(session, routing string) {
		t.Helper()
		facts := producedBy(busStatus(t, app), "session.routing.changed")
		mark = len(app.Log())
		setRouting(t, app, session, routing)
		if added := producedBy(busStatus(t, app), "session.routing.changed") - facts; added != 1 {
			t.Errorf("routing %s to %q added %d session.routing.changed facts, want 1", session, routing, added)
		}
	}
	delegatesTo := func(session string, want *protocol.SessionDelegatesTo) {
		t.Helper()
		testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool {
			return (s.DelegatesTo == nil) == (want == nil) && (want == nil || *s.DelegatesTo == *want)
		})
	}

	routedFrom("with no routing on the chain", leaf, "", protocol.DelegationRoute{Routing: "auto", From: protocol.DelegationRouteSourceSetting})
	delegatesTo(leaf, nil)

	routeAt(string(top.ID), "here")
	delegatesTo(leaf, &protocol.SessionDelegatesTo{Routing: "here", SetOn: top.ID})
	routedFrom("two levels below the top that routes here", leaf, "", protocol.DelegationRoute{Routing: "here", From: protocol.DelegationRouteSourceChain})

	routeAt(middle, "home")
	delegatesTo(leaf, &protocol.SessionDelegatesTo{Routing: "home", SetOn: protocol.SessionID(middle)})
	routedFrom("below a middle that routes to the home under a top that routes here", leaf, "", protocol.DelegationRoute{Routing: "home", From: protocol.DelegationRouteSourceChain})

	mark = len(app.Log())
	called := routedFrom("with --host here under a chain that routes to the home", leaf, "here", protocol.DelegationRoute{Routing: "here", From: protocol.DelegationRouteSourceCall})
	delegatesTo(called, &protocol.SessionDelegatesTo{Routing: "here", SetOn: protocol.SessionID(called)})

	routeAt(middle, "")
	routeAt(string(top.ID), "")
	delegatesTo(leaf, nil)
	routedFrom("once the chain's routings are cleared", leaf, "", protocol.DelegationRoute{Routing: "auto", From: protocol.DelegationRouteSourceSetting})
}

func TestRoutingIsRefusedAndIgnoredWhileItsFeatureIsOff(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "repository_resolver_enabled", "true")
	top, _, _ := w.RequestSpawn(app, fakeagent.Codex, w.Path("top"))
	if !top.Success {
		t.Fatalf("spawn: %s", protocol.Deref(top.Error))
	}
	w.Launched(string(top.ID))
	id := uuid.NewString()
	refused := testworld.Request(app, protocol.SetSessionRoutingMessage{Cmd: protocol.CmdSetSessionRouting, RequestID: id, SessionID: top.ID, Routing: protocol.Ptr("auto")},
		protocol.EventRoutingResult, func(r protocol.RoutingResultMessage) bool { return r.RequestID == id })
	if refused.Success || !strings.Contains(protocol.Deref(refused.Error), "delegation_routing_enabled") {
		t.Errorf("routing a session with the feature off answered %+v; want a refusal naming delegation_routing_enabled", refused)
	}
	cwd := w.Path("dispatch")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(cwd, "trusted")
	request := delegateFrom(string(top.ID), cwd, "Tidy", fakeagent.Codex)
	request.Host = protocol.Ptr("auto")
	if _, err := cli.Delegate(request); err == nil || !strings.Contains(err.Error(), "no machine") {
		t.Errorf("--host auto with the feature off answered %v; want the refusal of an unknown machine", err)
	}
	delegated, err := cli.Delegate(delegateFrom(string(top.ID), cwd, "Tidy", fakeagent.Codex))
	if err != nil {
		t.Fatal(err)
	}
	if delegated.Routing != nil {
		t.Errorf("a delegation with the feature off carries routing %+v; want none", delegated.Routing)
	}
}

func setGroups(app *testworld.Peer, machine string, groups ...string) protocol.RoutingResultMessage {
	id := uuid.NewString()
	return testworld.Request(app, protocol.SetMachineGroupsMessage{Cmd: protocol.CmdSetMachineGroups, RequestID: id, Machine: machine, Groups: groups},
		protocol.EventRoutingResult, func(r protocol.RoutingResultMessage) bool { return r.RequestID == id })
}

func TestAMachinesGroupsAreShownAndNameARoutingUntilCleared(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	routingOn(t, app)
	for _, name := range []string{"auto", "here", "home"} {
		if refused := setGroups(app, "home", name); refused.Success {
			t.Errorf("a group named %s was accepted; want a refusal, since %s is a routing", name, name)
		}
	}
	mark := len(app.Log())
	if set := setGroups(app, "home", "fast", "Fast", "gpu"); !set.Success {
		t.Fatalf("grouping the home: %s", protocol.Deref(set.Error))
	}
	testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return strings.Join(m.HomeGroups, ",") == "fast,gpu"
	})
	if later := w.App(); strings.Join(later.Initial.HomeGroups, ",") != "fast,gpu" {
		t.Errorf("a window that connects later is told the home's groups %v; want fast,gpu", later.Initial.HomeGroups)
	}
	setSetting(t, app, "delegation.routing", "gpu")

	mark = len(app.Log())
	if cleared := setGroups(app, "home"); !cleared.Success {
		t.Fatalf("clearing the home's groups: %s", protocol.Deref(cleared.Error))
	}
	testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.HomeGroups) == 0 })
	if result := trySetSetting(app, "delegation.routing", "gpu"); protocol.Deref(result.Success) || !strings.Contains(protocol.Deref(result.Error), "no machine or group") {
		t.Errorf("routing to a group no machine holds answered %+v; want a refusal naming the machines and groups", result)
	}
}

func TestDelegationRoutingChecksTheResolvedSessionKindOnEachCandidateMachine(t *testing.T) {
	w := newWorld(t, fakeagent.Agy, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	routingOn(t, app)
	setSetting(t, app, "chat_agents_enabled", "true")
	setSetting(t, app, "delegation.routing", "auto")
	projects := projectsFolder(t, app)
	shop := cloneAt(t, filepath.Join(projects, "shop"), "git@forge.test:acme/shop.git")
	runGit(t, shop, "update-ref", "refs/remotes/origin/main", "HEAD")
	o := startRoutedOutpost(t, w, app, true)
	o.holds("/far/projects/shop")

	roles := buildRole()
	roles.Roles[0].Choices[0].Selection = protocol.DelegationSelection{Harness: string(fakeagent.Agy), Kind: protocol.Ptr(protocol.SessionKindChat)}
	if saved := savePreferences(app, roles); !saved.Success {
		t.Fatalf("saving a chat-kind role for agy: %s", protocol.Deref(saved.Error))
	}

	assertOnHome := func(what string, result *protocol.DelegateResult, wantPane protocol.LayoutPaneKind) {
		t.Helper()
		route := protocol.Deref(result.Routing)
		if route.Routing != "auto" || route.From != protocol.DelegationRouteSourceSetting || route.Machine == "" || route.Machine == "far" {
			t.Errorf("%s: routed by %+v; want auto on the home", what, route)
		}
		if pane := app.Pane(string(result.SessionID)); pane.Kind != wantPane {
			t.Errorf("%s: opened in pane %+v; want %s", what, pane, wantPane)
		}
	}

	o.offers(protocol.Harness{
		ID:   string(fakeagent.Agy),
		Name: "agy",
		Chat: &protocol.HarnessAdapter{Offered: true, Installation: protocol.HarnessInstallationInstalled},
	})
	roleReq := brief(shop, "Implement auto-routed chat role")
	roleReq.Role = protocol.Ptr("build")
	roleReq.Checkout = delegateNewWorktree("feat/role-chat", "origin/main")
	roleDelegated, err := cli.Delegate(roleReq)
	if err != nil {
		t.Fatalf("auto-routed delegation with a chat-kind agy role: %v", err)
	}
	assertOnHome("chat-kind role", roleDelegated, protocol.LayoutPaneKindChat)

	o.offers()
	roleFilteredReq := delegateRepository(routedRepository, delegateNewWorktree("feat/role-chat-home-only", "main"))
	roleFilteredReq.Agent = nil
	roleFilteredReq.Role = protocol.Ptr("build")
	roleFiltered, err := cli.Delegate(roleFilteredReq)
	if err != nil {
		t.Fatalf("auto-routed chat-kind role delegation when far lacks agy: %v", err)
	}
	assertOnHome("chat-kind role with far lacking agy", roleFiltered, protocol.LayoutPaneKindChat)

	chatReq := delegateRepository(routedRepository, delegateNewWorktree("feat/flag-chat", "main"))
	chatReq.Agent = protocol.Ptr(string(fakeagent.Agy))
	chatReq.Kind = protocol.Ptr(protocol.SessionKindChat)
	chatReq.Effort = protocol.Ptr("")
	chatDelegated, err := cli.Delegate(chatReq)
	if err != nil {
		t.Fatalf("auto-routed delegation with --agent agy --chat: %v", err)
	}
	assertOnHome("--chat agy", chatDelegated, protocol.LayoutPaneKindChat)

	inheritedReq := delegateRepository(routedRepository, delegateNewWorktree("feat/inherited-chat", "main"))
	inheritedReq.Agent = nil
	inheritedReq.Kind = nil
	inheritedReq.Effort = protocol.Ptr("")
	inheritedReq.SourceSessionID = protocol.Ptr(roleDelegated.SessionID)
	inheritedDelegated, err := cli.Delegate(inheritedReq)
	if err != nil {
		t.Fatalf("auto-routed delegation inheriting agy chat from caller: %v", err)
	}
	assertOnHome("inherited agy chat", inheritedDelegated, protocol.LayoutPaneKindChat)

	o.offers(protocol.Harness{
		ID:   string(fakeagent.Claude),
		Name: "Claude Code",
		Chat: &protocol.HarnessAdapter{Offered: true, Installation: protocol.HarnessInstallationInstalled},
	})
	terminalReq := delegateRepository(routedRepository, delegateNewWorktree("feat/terminal-claude", "main"))
	terminalReq.Agent = protocol.Ptr(string(fakeagent.Claude))
	terminalReq.Kind = nil
	terminalDelegated, err := cli.Delegate(terminalReq)
	if err != nil {
		t.Fatalf("auto-routed terminal delegation for claude: %v", err)
	}
	assertOnHome("terminal claude", terminalDelegated, protocol.LayoutPaneKindAgent)

	if err := os.Remove(filepath.Join(w.Dir, "bin", string(fakeagent.Codex))); err != nil {
		t.Fatal(err)
	}
	o.offers(protocol.Harness{
		ID:   string(fakeagent.Codex),
		Name: "Codex",
		Chat: &protocol.HarnessAdapter{Offered: true, Installation: protocol.HarnessInstallationInstalled},
	})
	missingTerminalReq := delegateRepository(routedRepository, delegateNewWorktree("feat/terminal-codex", "main"))
	missingTerminalReq.Agent = protocol.Ptr(string(fakeagent.Codex))
	missingTerminalReq.Kind = nil
	if op, err := cli.StartDelegation(missingTerminalReq); err == nil {
		t.Errorf("terminal codex delegation when no machine offers codex terminal = op %+v, <nil>; want refusal", op)
	}

	if err := os.Remove(filepath.Join(w.Dir, "bin", string(fakeagent.Agy))); err != nil {
		t.Fatal(err)
	}
	o.offers()
	missingChatRoleReq := delegateRepository(routedRepository, delegateNewWorktree("feat/role-chat-missing", "main"))
	missingChatRoleReq.Agent = nil
	missingChatRoleReq.Role = protocol.Ptr("build")
	if op, err := cli.StartDelegation(missingChatRoleReq); err == nil {
		t.Errorf("chat-kind agy role when no machine offers agy chat = op %+v, <nil>; want refusal", op)
	}

	o.offers(protocol.Harness{
		ID:   string(fakeagent.Agy),
		Name: "agy",
		Chat: &protocol.HarnessAdapter{Offered: true, Installation: protocol.HarnessInstallationInstalled},
	})
	farChatRoleReq := delegateRepository(routedRepository, delegateNewWorktree("feat/role-chat-far", "main"))
	farChatRoleReq.Agent = nil
	farChatRoleReq.Role = protocol.Ptr("build")
	if _, err := cli.StartDelegation(farChatRoleReq); err != nil {
		t.Errorf("chat-kind agy role when only far offers agy chat: %v", err)
	}
}
