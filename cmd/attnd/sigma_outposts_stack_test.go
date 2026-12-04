package main_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func sigmaOutpostPair(t *testing.T, beforeStart ...func(*testworld.OutpostPair)) *testworld.OutpostPair {
	t.Helper()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Sigma))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Sigma))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	for _, fn := range beforeStart {
		fn(pair)
	}
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	requireStdout(t, home.Attn("settings", "set", "sigma_enabled", "true"), "true")
	awaitAgentAvailable(outpost.App(), fakeagent.Sigma)
	return pair
}

func requireNoHomeSigmaServer(t *testing.T, pair *testworld.OutpostPair) {
	t.Helper()
	if servers := pair.Home.AppServers(fakeagent.Sigma); servers != 0 {
		t.Fatalf("the home started %d Sigma servers, want none", servers)
	}
}

func outpostSigmaAtWork(t *testing.T, pair *testworld.OutpostPair) (string, *fakeagent.AppServer) {
	t.Helper()
	id := pair.Home.Spawn(pair.App, fakeagent.Sigma, pair.Outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) {
		m.Host = protocol.Ptr(pair.Host)
		m.InitialPrompt = protocol.Ptr("work on the outpost")
	})
	server := pair.Outpost.AppServer(fakeagent.Sigma)
	if got := server.Prompted(id).Text; got != "work on the outpost" {
		t.Fatalf("the outpost's Sigma server took %q", got)
	}
	testworld.AwaitSession(pair.App, id, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	return id, server
}

func annotateSigmaChat(t *testing.T, app *testworld.Peer, id, requestID, text string) {
	t.Helper()
	annotated := testworld.Request(app, protocol.SessionAnnotationsSubmitMessage{Cmd: protocol.CmdSessionAnnotationsSubmit, RequestID: requestID, SessionID: protocol.SessionID(id), Text: text},
		protocol.EventSessionAnnotationsSubmitResult, func(r protocol.SessionAnnotationsSubmitResultMessage) bool { return r.RequestID == requestID })
	if !annotated.Success {
		t.Fatalf("annotation %s: %+v", requestID, annotated)
	}
}

func TestAnOutpostSigmaSessionRunsOnTheOutpostsServerAndReportsToTheHome(t *testing.T) {
	pair := sigmaOutpostPair(t)
	id, server := outpostSigmaAtWork(t, pair)
	server.Reply(id, "Outpost ready. <!-- attn:state=waiting_input -->")
	session := testworld.AwaitSession(pair.App, id, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
	})
	if protocol.Deref(session.Host) != pair.Host || session.Agent != "sigma" {
		t.Fatalf("session = host %q agent %q, want sigma on %q", protocol.Deref(session.Host), session.Agent, pair.Host)
	}
	if pane := pair.App.Pane(id); pane.Kind != protocol.LayoutPaneKindChat || pane.RuntimeID != "" {
		t.Fatalf("the outpost Sigma session shows in pane %+v, want a chat pane with no terminal", pane)
	}
	requireNoHomeSigmaServer(t, pair)
	t.Logf("sigma chat %s on host %s is %s; the outpost's server took the prompt, the home started none", id, pair.Host, session.State)
}

func TestAMessageForAnOfflineOutpostSigmaSessionArrivesAfterItReconnects(t *testing.T) {
	pair := sigmaOutpostPair(t)
	app := pair.App
	id, server := outpostSigmaAtWork(t, pair)
	server.Reply(id, "Ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	sender := pair.Home.Spawn(app, fakeagent.Harness("shell"), pair.Home.Path("sender"))
	mark := app.EventCount()
	pair.Disconnect()
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachUnreachable)
	message, err := pair.Home.Client().AgentMsg(id, protocol.SessionID(sender), "continue when connected")
	if err != nil || message == nil || !strings.Contains(message.Detail, "outpost, which is unreachable") {
		t.Fatalf("offline message = %+v, %v", message, err)
	}
	mark = app.EventCount()
	pair.Reconnect()
	stopRetries := pair.Home.FireTimers(bridge.RetryTimer)
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()
	if prompt := server.Prompted(id).Text; !strings.Contains(prompt, "attn") {
		t.Fatalf("queued inbox ring = %q", prompt)
	}
	testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	server.Reply(id, "Connected. <!-- attn:state=waiting_input -->")
	testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	requireNoHomeSigmaServer(t, pair)
	t.Logf("offline message: %s; the ring reached the outpost's Sigma server after it reconnected", message.Detail)
}

func TestAHomeRestartWhileAnOutpostSigmaSessionWorksStartsNoHomeSigmaServer(t *testing.T) {
	pair := sigmaOutpostPair(t)
	id, server := outpostSigmaAtWork(t, pair)
	pair.Home.Stop()
	pair.Home.Start()
	app := pair.Home.App()
	outpostStateOnConnect(app, "outpost", protocol.OutpostStateConnected)
	testworld.AwaitSessionFromConnect(app, id, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	mark := app.EventCount()
	server.Reply(id, "Done while the home restarted. <!-- attn:state=waiting_input -->")
	testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
	})
	annotateSigmaChat(t, app, id, "after-restart", "after the home restart")
	if got := server.Prompted(id).Text; got != "after the home restart" {
		t.Fatalf("the outpost's Sigma server took %q after the home restart", got)
	}
	requireNoHomeSigmaServer(t, pair)
	t.Log("the home came back, the outpost's server kept the run and took the next prompt, and the home started no Sigma server")
}

func TestClosingAnOutpostSigmaSessionInterruptsItsRunOnTheOutpostsServer(t *testing.T) {
	pair := sigmaOutpostPair(t)
	id, server := outpostSigmaAtWork(t, pair)
	if err := pair.Home.Client().Unregister(protocol.SessionID(id)); err != nil {
		t.Fatal(err)
	}
	testworld.Await(pair.App, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == id
	})
	server.AwaitInterrupted(id)
	requireNoHomeSigmaServer(t, pair)
	t.Logf("closing %s at the home interrupted its conversation on the outpost's Sigma server", id)
}

func TestAnOutpostSigmaSessionThatClosesCompactingCompactsOnTheOutpostsServerAndThenCloses(t *testing.T) {
	pair := sigmaOutpostPair(t)
	id, server := outpostSigmaAtWork(t, pair)
	server.AnswerNextCompaction(id, fakeagent.ServerCompaction{Outcome: "compacted"})
	asked := pair.Outpost.Run(testworld.Invocation{Args: []string{"agent", "close", "--self", "--compact", "-m", compactOutpostReason}, Env: []string{"SIGMA_ROOT_CONVERSATION=" + id}})
	if asked.Code != 0 {
		t.Fatalf("agent close --self --compact on the outpost exited %d: %s%s", asked.Code, asked.Stdout, asked.Stderr)
	}
	server.Reply(id, "Fixed and closing. <!-- attn:state=idle -->")
	closed := testworld.Await(pair.App, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == id
	})
	if got := protocol.Deref(closed.SessionLedgerEntry.CloseReason); got != compactOutpostReason {
		t.Fatalf("the session closed for %q, want %q", got, compactOutpostReason)
	}
	if compacted, duringARun := server.Compactions(id); compacted != 1 || duringARun != 0 {
		t.Fatalf("the outpost's Sigma server compacted %d times, %d during a run, want once after the run", compacted, duringARun)
	}
	requireNoHomeSigmaServer(t, pair)
	t.Logf("%s compacted once on the outpost's Sigma server after its run, then closed for %q", id, compactOutpostReason)
}

func TestTheSigmaModelListForAnOutpostComesFromTheOutpostsServer(t *testing.T) {
	pair := sigmaOutpostPair(t)
	sigma := "sigma"
	r := testworld.Request(pair.App, protocol.AgentCatalogMessage{Cmd: protocol.CmdAgentCatalog, Host: pair.Host, ModelsFor: &sigma, RequestID: protocol.Ptr("models")},
		protocol.EventAgentCatalogResult, func(r protocol.AgentCatalogResultMessage) bool { return protocol.Deref(r.RequestID) == "models" })
	if !r.Success || r.Catalog == nil || len(r.Catalog.Models) == 0 {
		t.Fatalf("agent_catalog for sigma on the outpost = %+v", r)
	}
	if servers := pair.Outpost.AppServers(fakeagent.Sigma); servers != 1 {
		t.Fatalf("the outpost started %d Sigma servers to list models, want one", servers)
	}
	requireNoHomeSigmaServer(t, pair)
	t.Logf("%d Sigma models from the outpost's server (%s first); the home started none", len(r.Catalog.Models), r.Catalog.Models[0].ID)
}

func TestAHarnessIsRefusedOnAnOutpostOnlyWhenTheOutpostsCatalogLacksIt(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Sigma))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost.Vars = append(outpost.Vars, "ATTN_SIGMA_EXECUTABLE="+outpost.Path("no-sigma-here"))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	requireStdout(t, home.Attn("settings", "set", "sigma_enabled", "true"), "true")
	testworld.Await(outpost.App(), protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
		h, ok := testworld.FindHarness(m.Harnesses, "sigma")
		return ok && h.Offered && h.Installation == protocol.HarnessInstallationMissing
	})
	withHost := func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) }
	denied, _, _ := home.RequestSpawn(pair.App, fakeagent.Sigma, outpost.Path("agent"), withHost)
	if want := `agent "sigma" is not available on`; denied.Success || !strings.Contains(protocol.Deref(denied.Error), want) {
		t.Fatalf("Sigma on an outpost without it = %v %q, want %q", denied.Success, protocol.Deref(denied.Error), want)
	}
	if servers := home.AppServers(fakeagent.Sigma); servers != 0 {
		t.Fatalf("the refused launch started %d Sigma servers at the home", servers)
	}
	id := home.Spawn(pair.App, fakeagent.Claude, outpost.Path("agent"), withHost)
	outpost.LaunchedCarrying(pair.App.Terminal(id))
	t.Logf("refused by the outpost's catalog: %s; Claude, which the outpost offers, launches there", protocol.Deref(denied.Error))
}

func TestAnOpenOutpostSigmaSessionStillTakesInputAfterSigmaIsTurnedOffWhileANewOneIsRefused(t *testing.T) {
	pair := sigmaOutpostPair(t)
	app := pair.App
	id, server := outpostSigmaAtWork(t, pair)
	server.Reply(id, "Ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	outpostApp := pair.Outpost.App()
	mark := outpostApp.EventCount()
	requireStdout(t, pair.Home.Attn("settings", "set", "sigma_enabled", "false"), "false")
	testworld.AwaitSince(outpostApp, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return m.Settings["sigma_enabled"] == "false" })
	annotateSigmaChat(t, app, id, "after-off", "still there?")
	if got := server.Prompted(id).Text; got != "still there?" {
		t.Fatalf("the open outpost Sigma conversation took %q with sigma_enabled off, want the annotation", got)
	}
	denied, _, _ := pair.Home.RequestSpawn(app, fakeagent.Sigma, pair.Outpost.Path("new"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	if want := `agent "sigma" is not available`; denied.Success || !strings.Contains(protocol.Deref(denied.Error), want) {
		t.Fatalf("a new Sigma launch on the outpost with sigma_enabled off = %v %q, want %q", denied.Success, protocol.Deref(denied.Error), want)
	}
	requireNoHomeSigmaServer(t, pair)
	t.Logf("with sigma_enabled off, %s on the outpost took the annotation; a new launch was refused: %s", id, protocol.Deref(denied.Error))
}

func awaitHomeAdoptedSession(app *testworld.Peer, label string) protocol.Session {
	app.T.Helper()
	for _, s := range app.Initial.Sessions {
		if s.Label == label {
			return s
		}
	}
	return *testworld.Await(app, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && e.Session.Label == label
	}).Session
}

func homeSessionsWithLabel(t *testing.T, pair *testworld.OutpostPair, label string) []protocol.Session {
	t.Helper()
	list, err := pair.Home.Client().List("")
	if err != nil {
		t.Fatalf("list home sessions: %v", err)
	}
	var matches []protocol.Session
	for _, s := range list.Sessions {
		if s.Label == label {
			matches = append(matches, s)
		}
	}
	return matches
}

func TestAnOutpostSigmaWorkerAdoptsAtHomeAndActsAsItsOwnSessionOnTheOutpost(t *testing.T) {
	pair := sigmaOutpostPair(t)
	parent, server := outpostSigmaAtWork(t, pair)
	mark := pair.App.EventCount()
	server.Reply(parent, "Parent ready. <!-- attn:state=idle -->")
	testworld.AwaitSessionSince(pair.App, mark, parent, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	var planted struct {
		ID string `json:"id"`
	}
	pair.Home.Run(testworld.Invocation{Args: []string{"seed", "plant", "outpost worker target", "--json"}}).JSON(t, &planted)
	if planted.ID == "" {
		t.Fatal("seed plant returned empty id")
	}

	server.Worker(parent, "outpost-worker", "audit")
	presence := pair.Outpost.Run(testworld.Invocation{
		Args: []string{"presence", "--session-id"},
		Env:  []string{"SIGMA_ROOT_CONVERSATION=outpost-worker"},
	})
	if presence.Code != 0 {
		t.Fatalf("outpost worker presence failed (%d): %s%s", presence.Code, presence.Stdout, presence.Stderr)
	}
	workerID := strings.TrimSpace(presence.Stdout)
	if workerID == "" || workerID == parent {
		t.Fatalf("outpost worker presence = %q, want distinct adopted worker session (parent=%s)", workerID, parent)
	}

	adopted := awaitHomeAdoptedSession(pair.App, "audit")
	if string(adopted.ID) != workerID {
		t.Errorf("home adopted worker id = %s, want %s from outpost presence", adopted.ID, workerID)
	}
	if protocol.Deref(adopted.Host) != pair.Host || adopted.Agent != "sigma" {
		t.Errorf("adopted worker metadata = host %q agent %q, want sigma on %q", protocol.Deref(adopted.Host), adopted.Agent, pair.Host)
	}
	testworld.AwaitSessionFromConnect(pair.App, workerID, func(s protocol.Session) bool {
		return !protocol.Deref(s.Hidden)
	})
	if pane := pair.App.Pane(workerID); pane.Kind != protocol.LayoutPaneKindChat || pane.RuntimeID != "" {
		t.Errorf("the outpost worker shows in pane %+v, want a chat pane with no terminal", pane)
	}

	note := pair.Outpost.Run(testworld.Invocation{
		Args: []string{"seed", "note", planted.ID, "-m", "Note from outpost worker."},
		Env:  []string{"SIGMA_ROOT_CONVERSATION=outpost-worker"},
	})
	if note.Code != 0 {
		t.Fatalf("outpost worker seed note failed (%d): %s%s", note.Code, note.Stdout, note.Stderr)
	}
	var notes struct {
		Notes []protocol.SeedNote `json:"notes"`
	}
	pair.Home.Run(testworld.Invocation{Args: []string{"seed", "notes", planted.ID, "--json"}}).JSON(t, &notes)
	if len(notes.Notes) == 0 || string(notes.Notes[0].Author.Ref) != "session:"+workerID {
		t.Fatalf("seed notes = %+v, want newest author.ref session:%s", notes.Notes, workerID)
	}

	mark = pair.App.EventCount()
	server.Work("outpost-worker")
	testworld.AwaitSessionSince(pair.App, mark, workerID, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	mark = pair.App.EventCount()
	server.Reply("outpost-worker", "Audit finished. <!-- attn:state=idle -->")
	testworld.AwaitSessionSince(pair.App, mark, workerID, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if got := homeSessionsWithLabel(t, pair, "audit"); len(got) != 1 {
		t.Fatalf("home sessions titled audit = %d, want 1", len(got))
	}
	requireNoHomeSigmaServer(t, pair)
}

func TestAnOutpostSigmaWorkerCreatedWhileOfflineAdoptsWhenTheBridgeReturnsAndSurvivesOutpostRestart(t *testing.T) {
	var deferred *testworld.Pause
	pair := sigmaOutpostPair(t, func(p *testworld.OutpostPair) {
		deferred = p.Outpost.PauseAt(pausepoint.OutpostAdoptionDeferred)
	})
	outpostApp := pair.Outpost.App()
	parent, server := outpostSigmaAtWork(t, pair)
	mark := pair.App.EventCount()
	server.Reply(parent, "Parent idle. <!-- attn:state=idle -->")
	testworld.AwaitSessionSince(pair.App, mark, parent, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	outpostMark := outpostApp.EventCount()
	mark = pair.App.EventCount()
	pair.Disconnect()
	outpostReachSince(pair.App, mark, "outpost", protocol.OutpostReachUnreachable)
	testworld.AwaitSince(outpostApp, outpostMark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings["outpost_state"] == "off"
	})

	server.Worker(parent, "offline-worker", "offline audit")
	server.Work("offline-worker")
	deferred.Await()
	deferred.Release()

	mark = pair.App.EventCount()
	pair.Reconnect()
	reconnecting := pair.Home.FireTimers(bridge.RetryTimer)
	outpostReachSince(pair.App, mark, "outpost", protocol.OutpostReachReachable)
	reconnecting()

	adopted := awaitHomeAdoptedSession(pair.App, "offline audit")
	workerID := string(adopted.ID)
	if protocol.Deref(adopted.Host) != pair.Host || adopted.Agent != "sigma" {
		t.Fatalf("offline-adopted worker = host %q agent %q, want sigma on %q", protocol.Deref(adopted.Host), adopted.Agent, pair.Host)
	}
	testworld.AwaitSessionFromConnect(pair.App, workerID, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWorking && !protocol.Deref(s.Hidden)
	})
	if pane := pair.App.Pane(workerID); pane.Kind != protocol.LayoutPaneKindChat || pane.RuntimeID != "" {
		t.Errorf("the offline-adopted worker shows in pane %+v, want a chat pane with no terminal", pane)
	}
	requireNoHomeSigmaServer(t, pair)

	mark = pair.App.EventCount()
	pair.Disconnect()
	outpostReachSince(pair.App, mark, "outpost", protocol.OutpostReachUnreachable)
	pair.Outpost.Stop()
	pair.Outpost.Start()
	mark = pair.App.EventCount()
	pair.Reconnect()
	stopRetries := pair.Home.FireTimers(bridge.RetryTimer)
	defer stopRetries()
	outpostReachSince(pair.App, mark, "outpost", protocol.OutpostReachReachable)

	replyMark := pair.App.EventCount()
	server.Reply("offline-worker", "Done after outpost restart. <!-- attn:state=idle -->")
	testworld.AwaitSessionSince(pair.App, replyMark, workerID, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if got := homeSessionsWithLabel(t, pair, "offline audit"); len(got) != 1 {
		t.Fatalf("home sessions titled offline audit after outpost restart = %d, want 1", len(got))
	}
	requireNoHomeSigmaServer(t, pair)
}

func TestHomeAndOutpostSigmaWorkersWithTheSameConversationIDStaySeparate(t *testing.T) {
	pair := sigmaOutpostPair(t)
	awaitAgentAvailable(pair.App, fakeagent.Sigma)

	homeParent := pair.Home.Spawn(pair.App, fakeagent.Sigma, pair.Home.Path("home-agent"), func(m *protocol.SpawnSessionMessage) {
		m.InitialPrompt = protocol.Ptr("work at home")
	})
	homeServer := pair.Home.AppServer(fakeagent.Sigma)
	homeServer.Prompted(homeParent)
	testworld.AwaitSession(pair.App, homeParent, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	mark := pair.App.EventCount()
	homeServer.Reply(homeParent, "Home ready. <!-- attn:state=idle -->")
	testworld.AwaitSessionSince(pair.App, mark, homeParent, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	outpostParent, outpostServer := outpostSigmaAtWork(t, pair)
	mark = pair.App.EventCount()
	outpostServer.Reply(outpostParent, "Outpost ready. <!-- attn:state=idle -->")
	testworld.AwaitSessionSince(pair.App, mark, outpostParent, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	homeServer.Worker(homeParent, "2", "home worker")
	homeServer.Work("2")
	outpostServer.Worker(outpostParent, "2", "outpost worker")
	outpostServer.Work("2")

	homeWorker := awaitHomeAdoptedSession(pair.App, "home worker")
	outpostWorker := awaitHomeAdoptedSession(pair.App, "outpost worker")
	if homeWorker.ID == outpostWorker.ID {
		t.Fatalf("home and outpost workers with conversation id 2 collided into %s", homeWorker.ID)
	}
	if protocol.Deref(homeWorker.Host) != "" || protocol.Deref(outpostWorker.Host) != pair.Host {
		t.Fatalf("hosts = home:%q outpost:%q, want \"\" and %q", protocol.Deref(homeWorker.Host), protocol.Deref(outpostWorker.Host), pair.Host)
	}
	testworld.AwaitSessionFromConnect(pair.App, string(homeWorker.ID), func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWorking && !protocol.Deref(s.Hidden)
	})
	testworld.AwaitSessionFromConnect(pair.App, string(outpostWorker.ID), func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWorking && !protocol.Deref(s.Hidden)
	})
	for _, worker := range []protocol.Session{homeWorker, outpostWorker} {
		if pane := pair.App.Pane(string(worker.ID)); pane.Kind != protocol.LayoutPaneKindChat || pane.RuntimeID != "" {
			t.Errorf("worker %s shows in pane %+v, want a chat pane with no terminal", worker.ID, pane)
		}
	}

	homePresence := pair.Home.Run(testworld.Invocation{
		Args: []string{"presence", "--session-id"},
		Env:  []string{"SIGMA_ROOT_CONVERSATION=2"},
	})
	if homePresence.Code != 0 || strings.TrimSpace(homePresence.Stdout) != string(homeWorker.ID) {
		t.Fatalf("home presence for SIGMA_ROOT_CONVERSATION=2 = (%d) %q %s, want %s", homePresence.Code, homePresence.Stdout, homePresence.Stderr, homeWorker.ID)
	}
	outpostPresence := pair.Outpost.Run(testworld.Invocation{
		Args: []string{"presence", "--session-id"},
		Env:  []string{"SIGMA_ROOT_CONVERSATION=2"},
	})
	if outpostPresence.Code != 0 || strings.TrimSpace(outpostPresence.Stdout) != string(outpostWorker.ID) {
		t.Fatalf("outpost presence for SIGMA_ROOT_CONVERSATION=2 = (%d) %q %s, want %s", outpostPresence.Code, outpostPresence.Stdout, outpostPresence.Stderr, outpostWorker.ID)
	}

	for _, label := range []string{"home worker", "outpost worker"} {
		matches := homeSessionsWithLabel(t, pair, label)
		if len(matches) != 1 || len(matches[0].ConversationSharedWith) != 0 {
			t.Fatalf("%s session list = %+v, want 1 session with empty conversation_shared_with", label, matches)
		}
	}

	if err := pair.Home.Client().Unregister(outpostWorker.ID); err != nil {
		t.Fatalf("close outpost worker: %v", err)
	}
	testworld.Await(pair.App, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && e.SessionLedgerEntry.ID == outpostWorker.ID
	})
	outpostServer.AwaitInterrupted("2")
	if still := homeSessionsWithLabel(t, pair, "home worker"); len(still) != 1 || still[0].State != protocol.SessionStateWorking {
		t.Fatalf("home worker after closing outpost worker = %+v, want still open and working", still)
	}
}

func TestAnAnnotationAndAReloadOfAnOutpostSigmaSessionStartNoHomeSigmaServer(t *testing.T) {
	pair := sigmaOutpostPair(t)
	id, server := outpostSigmaAtWork(t, pair)
	server.Reply(id, "Ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(pair.App, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	annotateSigmaChat(t, pair.App, id, "outpost-annotation", "check the totals")
	if got := server.Prompted(id); got.Text != "check the totals" {
		t.Fatalf("the outpost's server took %+v, want the annotation", got)
	}
	reloaded := testworld.Request(pair.App, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(id), Cols: 100, Rows: 30},
		protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == id })
	if !reloaded.Success {
		t.Fatalf("reload: %s", protocol.Deref(reloaded.Error))
	}
	requireNoHomeSigmaServer(t, pair)
}

func TestEveryChatAccountCommandForAnOutpostRunsOnTheOutpostsServer(t *testing.T) {
	pair := sigmaOutpostPair(t, func(p *testworld.OutpostPair) {
		p.Outpost.ServeProvidersAtNextBoot(
			fakeagent.ServerProvider{ID: "claude", Status: "signed_out", SignIn: []string{"terminal"}, Account: "claude account"},
			fakeagent.ServerProvider{ID: "agy", Status: "not_installed", CanInstall: true, SignIn: []string{"paste_code"}, Account: "agy account"},
			fakeagent.ServerProvider{ID: "openai", Status: "signed_out", SignIn: []string{"browser"}, Account: "openai account"},
		)
	})
	app, host := pair.App, pair.Host
	if agy := testworld.ChatProviders(app, host, "sigma")["agy"]; agy.Status != protocol.ChatProviderStatusNotInstalled || !protocol.Deref(agy.CanInstall) {
		t.Fatalf("agy on the outpost = %+v, want not installed and installable", agy)
	}
	server := pair.Outpost.AppServer(fakeagent.Sigma)

	cancelled := testworld.SendChatInstall(app, host, "sigma", "agy", false)
	server.AwaitInstall("agy")
	if answer := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, host, "sigma", "agy", true)); answer.Install == nil || answer.Install.Phase != protocol.ChatInstallPhaseCancelled {
		t.Fatalf("cancelling agy's install on the outpost answered %+v", answer)
	}
	testworld.AwaitChatInstall(app, cancelled)
	installing := testworld.SendChatInstall(app, host, "sigma", "agy", false)
	server.AwaitInstall("agy")
	server.FinishInstall("agy", "succeeded")
	if installed := testworld.AwaitChatInstall(app, installing); installed.Provider == nil || installed.Provider.Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("installing agy on the outpost answered %+v, want agy signed out", installed)
	}

	answers := map[string]protocol.ChatSignInAnswerMessage{
		"agy":    {Pasted: protocol.Ptr(fakeagent.SignInCode)},
		"openai": {},
		"claude": {Exited: protocol.Ptr(true)},
	}
	for provider, answer := range answers {
		started := testworld.StartChatSignIn(app, host, "sigma", provider)
		if !started.Success {
			t.Fatalf("starting %s's sign-in on the outpost: %s", provider, protocol.Deref(started.Error))
		}
		if provider == "claude" {
			if again := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Host: host, Agent: "sigma", Provider: provider, Flow: started.SignIn.Flow, Cancel: protocol.Ptr(true)}); again.SignIn == nil || again.SignIn.Phase != protocol.ChatSignInPhaseCancelled {
				t.Fatalf("cancelling claude's sign-in on the outpost answered %+v", again)
			}
			started = testworld.StartChatSignIn(app, host, "sigma", provider)
		}
		if provider == "openai" {
			answer.Pasted = protocol.Ptr(fakeagent.LandedAddress(*started.SignIn.URL))
		}
		answer.Host, answer.Agent, answer.Provider, answer.Flow = host, "sigma", provider, started.SignIn.Flow
		if ended := testworld.AnswerChatSignIn(app, answer); ended.SignIn == nil || ended.SignIn.Phase != protocol.ChatSignInPhaseSucceeded {
			t.Fatalf("answering %s's sign-in on the outpost answered %+v", provider, ended)
		}
	}
	for provider, p := range testworld.ChatProviders(app, host, "sigma") {
		if p.Status != protocol.ChatProviderStatusReady {
			t.Fatalf("%s on the outpost after signing in = %+v, want ready", provider, p)
		}
	}
	if after := testworld.ChatSignOut(app, host, "sigma", "agy"); after["agy"].Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("agy on the outpost after signing out = %+v", after["agy"])
	}
	leaving := pair.Home.App()
	abandoned := testworld.StartChatSignIn(leaving, host, "sigma", "agy")
	if !abandoned.Success {
		t.Fatalf("starting agy's sign-in on the outpost from a second app: %s", protocol.Deref(abandoned.Error))
	}
	leaving.Close()
	if ended := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Host: host, Agent: "sigma", Provider: "agy", Flow: abandoned.SignIn.Flow}); ended.SignIn == nil || ended.SignIn.Phase != protocol.ChatSignInPhaseCancelled {
		t.Fatalf("agy's sign-in on the outpost after the app that started it left answered %+v, want it cancelled", ended)
	}
	if removed := testworld.RemoveChatProvider(app, host, "sigma", "agy"); !removed.Success {
		t.Fatalf("removing agy on the outpost: %s", protocol.Deref(removed.Error))
	}
	if agy := testworld.ChatProviders(app, host, "sigma")["agy"]; agy.Status != protocol.ChatProviderStatusNotInstalled {
		t.Fatalf("agy on the outpost after removing = %+v, want not installed", agy)
	}
	requireNoHomeSigmaServer(t, pair)
	t.Log("install, cancel, three sign-ins, a sign-out, a sign-in its app left and a remove for the outpost ran on the outpost's Sigma server; the home started none")
}

func TestAnOutpostSignInIsCancelledOnReconnectWhenItsLastAppLeft(t *testing.T) {
	pair := sigmaOutpostPair(t, func(p *testworld.OutpostPair) {
		p.Outpost.ServeProvidersAtNextBoot(
			fakeagent.ServerProvider{ID: "claude", Status: "signed_out", SignIn: []string{"terminal"}},
			fakeagent.ServerProvider{ID: "openai", Status: "signed_out", SignIn: []string{"browser"}},
			fakeagent.ServerProvider{ID: "agy", Status: "signed_out", SignIn: []string{"paste_code"}, Account: "agy account"},
		)
	})
	app, leaving, host := pair.App, pair.Home.App(), pair.Host
	otherProfile := addProfile(t, leaving, "work")
	start := func(peer *testworld.Peer, provider string) string {
		t.Helper()
		result := testworld.StartChatSignIn(peer, host, "sigma", provider)
		if result.SignIn == nil || result.SignIn.Phase != protocol.ChatSignInPhaseWaiting {
			t.Fatalf("starting %s answered %+v, want waiting", provider, result)
		}
		return result.SignIn.Flow
	}
	abandoned := start(leaving, "claude")
	waiting := start(leaving, "openai")
	shared := start(leaving, "agy")
	if joined := start(app, "agy"); joined != shared {
		t.Fatalf("the second app joined %s, want the first app's flow %s", joined, shared)
	}

	mark := app.EventCount()
	pair.Disconnect()
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachUnreachable)
	const selectRequest = "leave-sign-ins"
	selected := testworld.Request(leaving, protocol.ProfileSelectMessage{Cmd: protocol.CmdProfileSelect, ProfileID: otherProfile.ID, RequestID: selectRequest},
		protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool { return m.RequestID == selectRequest })
	if !selected.Success {
		t.Fatalf("switching profile while the outpost was unreachable: %s", protocol.Deref(selected.Error))
	}

	mark = app.EventCount()
	pair.Reconnect()
	stopRetries := pair.Home.FireTimers(bridge.RetryTimer)
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()
	if fresh := start(app, "claude"); fresh == abandoned {
		t.Fatalf("the new Claude sign-in rejoined abandoned flow %s after the outpost reconnected", fresh)
	}
	cancelled := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{
		Host: host, Agent: "sigma", Provider: "openai", Flow: waiting,
	})
	if cancelled.SignIn == nil || cancelled.SignIn.Phase != protocol.ChatSignInPhaseCancelled {
		t.Fatalf("the abandoned sign-in without a new start returned %+v, want cancelled", cancelled)
	}
	answer := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{
		Host: host, Agent: "sigma", Provider: "agy", Flow: shared, Pasted: protocol.Ptr(fakeagent.SignInCode),
	})
	if answer.SignIn == nil || answer.SignIn.Phase != protocol.ChatSignInPhaseSucceeded {
		t.Fatalf("answering the sign-in still held by another app returned %+v, want succeeded", answer)
	}
}
