package daemon_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func automationJoiningQueue(name, joinQueue, dir string) string {
	return fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: %s
%strigger: {type: manual}
prompt: Triage what came in overnight.
launch: {driver: claude}
location: {type: directory, path: %q}
`, name, joinQueue, dir)
}

const closeWhenDoneLine = "This run is in the automations queue, which the user works through when they choose. When you finish, close yourself if the result needs nothing from the user"

func TestOnlyARunThatStartsInTheAutomationsQueueIsToldToCloseItselfWhenItHasNothingForTheUser(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	dir := w.Path("shop")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	outside := applyAutomation(t, cli, automationJoiningQueue("Triage", "join_queue: false\n", dir))
	joining := applyAutomation(t, cli, automationJoiningQueue("Review", "", dir))

	run := func(id int, request string) protocol.SessionID {
		t.Helper()
		started := testworld.Request(app, protocol.AutomationRunMessage{Cmd: protocol.CmdAutomationRun, DefinitionID: id, RequestID: request},
			protocol.EventAutomationRunResult, automationAnswer[protocol.AutomationRunResultMessage](request))
		if !started.Success || protocol.Deref(started.Run.SessionID) == "" {
			t.Fatalf("running automation %d: %+v", id, started)
		}
		return protocol.Deref(started.Run.SessionID)
	}
	opening := func(session protocol.SessionID) string {
		t.Helper()
		return w.Launched(string(session)).Prompted()
	}

	outsideRun := run(outside.ID, "triage")
	if prompt := opening(outsideRun); !strings.Contains(prompt, closeWhenDoneLine) || !strings.Contains(prompt, "agent_close({self: true") {
		t.Errorf("a run of a join_queue false automation opens on %q, want it told to close itself when it has nothing for the user", prompt)
	}
	if prompt := opening(run(joining.ID, "review")); strings.Contains(prompt, closeWhenDoneLine) || strings.Contains(prompt, inQueueLine) {
		t.Errorf("a run of a join_queue true automation opens on %q, want no close-yourself line", prompt)
	}

	request := delegateFrom(string(outsideRun), dir, "Look into the failing payment webhook", fakeagent.Claude)
	request.RequestID = "webhook"
	delegated := testworld.Request(app, request, protocol.EventDelegateResult,
		func(m protocol.DelegateResultMessage) bool { return protocol.Deref(m.RequestID) == "webhook" })
	if !delegated.Success {
		t.Fatalf("delegating from the run: %s", protocol.Deref(delegated.Error))
	}
	if prompt := opening(delegated.Result.SessionID); strings.Contains(prompt, closeWhenDoneLine) {
		t.Errorf("a delegate of an automations-queue run opens on %q, want no close-yourself line", prompt)
	}

	applyAutomation(t, cli, fmt.Sprintf("id: %d\n", outside.ID)+automationJoiningQueue("Triage", "join_queue: true\n", dir))
	if prompt := opening(run(outside.ID, "triage-joined")); strings.Contains(prompt, closeWhenDoneLine) {
		t.Errorf("a run that starts after its automation joined the queue opens on %q, want no close-yourself line", prompt)
	}
}

const inQueueLine = "This run waits for the user in their queue. When you finish, do not close yourself"

func TestEachOccurrenceAKeptAgentReceivesCarriesTheQueueGuidanceOfItsAutomationWhenDelivered(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	if err := os.MkdirAll(w.Path(""), 0o755); err != nil {
		t.Fatal(err)
	}
	singleton := func(name, joinQueue string) string {
		spec := strings.Replace(automationSingletonSpec(w, name, "latest", ""), "*/2 * * * *", "@every 1s", 1)
		return strings.Replace(spec, "trigger:", "join_queue: "+joinQueue+"\ntrigger:", 1)
	}
	occurrence := func(id int, earlier ...string) protocol.AutomationRunSummary {
		t.Helper()
		run := awaitNextDeliveredRun(t, w, app, id, earlier...)
		setAutomationEnabled(t, cli, id, false)
		return run
	}
	since := regexp.MustCompile("since: ([0-9]+)")
	toldOnItsSeed := func(agent *fakeagent.Run, seed string) string {
		t.Helper()
		agent.DeliveredPrompt()
		update := inboxContents(readInbox(t, cli, agent.SessionID, 0).Items)
		bookmark := since.FindStringSubmatch(update)
		if !strings.Contains(update, seed) || bookmark == nil {
			t.Fatalf("the kept agent's inbox holds %q, want an update to %s to read since a bookmark", update, seed)
		}
		from, _ := strconv.Atoi(bookmark[1])
		shown, err := cli.SeedShowSince(protocol.SessionID(agent.SessionID), seed, from)
		if err != nil {
			t.Fatal(err)
		}
		bodies := make([]string, 0, len(shown.Notes))
		for _, note := range shown.Notes {
			bodies = append(bodies, note.Body)
		}
		return strings.Join(bodies, "\n")
	}
	keptAcrossAFlip := func(name, before, after string) (opening, next string) {
		t.Helper()
		id := applyAutomation(t, cli, singleton(name, before)).ID
		first := occurrence(id)
		session := protocol.Deref(first.SessionID)
		agent := w.Launched(string(session))
		opening = agent.Prompted()
		agent.Reply("Swept. <!-- attn:state=idle -->")
		applyAutomation(t, cli, automationEditSpec(id, singleton(name, after)))
		setAutomationEnabled(t, cli, id, true)
		second := occurrence(id, first.ID)
		if protocol.Deref(second.SessionID) != session || protocol.Deref(second.SeedID) != protocol.Deref(first.SeedID) {
			t.Fatalf("after join_queue went from %s to %s the next occurrence ran on %s/%s, want the kept session %s on %s", before, after, protocol.Deref(second.SessionID), protocol.Deref(second.SeedID), session, protocol.Deref(first.SeedID))
		}
		next = toldOnItsSeed(agent, protocol.Deref(second.SeedID))
		if !strings.Contains(next, second.ID) {
			t.Fatalf("the kept agent read %q, want the occurrence %s", next, second.ID)
		}
		return opening, next
	}

	opening, next := keptAcrossAFlip("Triage", "false", "true")
	if !strings.Contains(opening, closeWhenDoneLine) {
		t.Fatalf("the kept agent of a join_queue false automation opened on %q, want it told to close itself", opening)
	}
	if !strings.Contains(next, inQueueLine) || strings.Contains(next, closeWhenDoneLine) {
		t.Errorf("after the automation joined the queue the kept agent read %q, want it told to end its turn for the user and not close itself", next)
	}

	opening, next = keptAcrossAFlip("Sweep", "true", "false")
	if strings.Contains(opening, closeWhenDoneLine) || strings.Contains(opening, inQueueLine) {
		t.Fatalf("the kept agent of a join_queue true automation opened on %q, want no queue guidance", opening)
	}
	if !strings.Contains(next, closeWhenDoneLine) || !strings.Contains(next, "agent_close({self: true") || strings.Contains(next, inQueueLine) {
		t.Errorf("after the automation left the queue the kept agent read %q, want it told to close itself when it has nothing for the user", next)
	}
}

func TestAKeptAgentOpensItsTurnAfterAQuietOccurrenceWhenTheResultNeedsTheUser(t *testing.T) {
	for _, surface := range []string{"cli", "tools"} {
		for _, joinQueue := range []string{"true", "false"} {
			t.Run(surface+"/join_queue_"+joinQueue, func(t *testing.T) {
				keptAgentFollowsAQuietOccurrence(t, surface, joinQueue)
			})
		}
	}
}

func keptAgentFollowsAQuietOccurrence(t *testing.T, surface, joinQueue string) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	if err := os.MkdirAll(w.Path(""), 0o755); err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "queue_mode_enabled", "true")
	setSetting(t, app, "queue_quiet_notifications", "true")
	harness := fakeagent.Claude
	var toolless *fakeagent.AppServer
	if surface == "cli" {
		harness, toolless = fakeagent.Sigma, sigmaServerRefusingTheTools(t, w, app)
	}
	spec := strings.NewReplacer("*/2 * * * *", "@every 1s", "driver: claude", "driver: "+string(harness)).Replace(automationSingletonSpec(w, "Sweep", "latest", ""))
	id := applyAutomation(t, cli, strings.Replace(spec, "trigger:", "join_queue: "+joinQueue+"\ntrigger:", 1)).ID
	occurrence := func(earlier ...string) protocol.AutomationRunSummary {
		t.Helper()
		setAutomationEnabled(t, cli, id, true)
		run := awaitNextDeliveredRun(t, w, app, id, earlier...)
		setAutomationEnabled(t, cli, id, false)
		return run
	}

	first := occurrence()
	session, seed := protocol.Deref(first.SessionID), protocol.Deref(first.SeedID)
	agent := keptAgentOf(w, app, toolless, string(session))
	agent.takes()
	working := testworld.AwaitSession(app, string(session), func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	agent.stops("Swept.")
	stopped := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if protocol.Deref(stopped.TurnOwed) {
		stopped = settleFromApp(app, stopped)
	}
	var tools agentToolsCaller
	if surface == "tools" {
		tools = agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(string(session)))}
	}

	since := regexp.MustCompile("(?:--since |since: )([0-9]+)")
	recorded := w.PauseEvery(pausepoint.InboxRingRecorded)
	quietOccurrence := func(run protocol.AutomationRunSummary) (protocol.Session, string) {
		t.Helper()
		if protocol.Deref(run.SessionID) != session || protocol.Deref(run.SeedID) != seed {
			t.Fatalf("occurrence %s ran on %s/%s, want the kept session %s on %s", run.ID, protocol.Deref(run.SessionID), protocol.Deref(run.SeedID), session, seed)
		}
		agent.takes()
		recorded.Await()
		recorded.Release()
		working := testworld.AwaitStateAfter(app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		inbox := readInbox(t, cli, string(session), 0)
		bookmark := since.FindStringSubmatch(inboxContents(inbox.Items))
		if !protocol.Deref(inbox.QuietNotifications) || bookmark == nil {
			t.Fatalf("the kept agent's inbox is %+v, want a quiet update to its seed since a bookmark", inbox)
		}
		from, _ := strconv.Atoi(bookmark[1])
		shown, err := cli.SeedShowSince(session, seed, from)
		if err != nil {
			t.Fatal(err)
		}
		for _, note := range shown.Notes {
			if strings.Contains(note.Body, run.ID) {
				return working, note.Body
			}
		}
		t.Fatalf("seed %s holds no note for occurrence %s", seed, run.ID)
		return protocol.Session{}, ""
	}
	follow := func(note string, needsUser bool) {
		t.Helper()
		switch {
		case needsUser && surface == "cli" && strings.Contains(note, "run `attn turn open`"):
			if _, err := cli.AgentTurn(session, protocol.AgentTurnActionOpen); err != nil {
				t.Fatal(err)
			}
		case needsUser && surface == "tools" && strings.Contains(note, "pass `turn_open()` to `attn_record`"):
			if text, failed := tools.script(t, "attn_record", "turn_open()"); failed {
				t.Fatalf("turn_open refused: %s", text)
			}
		case !needsUser && surface == "cli" && strings.Contains(note, "run `attn agent close --self"):
			if _, err := cli.AgentClose(string(session), session, "Nothing to act on."); err != nil {
				t.Fatal(err)
			}
		case !needsUser && surface == "tools" && strings.Contains(note, "pass `agent_close({self: true"):
			if text, failed := tools.script(t, "attn_do", `agent_close({self: true, reason: "Nothing to act on."})`); failed {
				t.Fatalf("agent_close refused: %s", text)
			}
		}
	}

	second := occurrence(first.ID)
	working, note := quietOccurrence(second)
	follow(note, true)
	agent.stops("The sweep found a regression to review.")
	stopped = testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if !protocol.Deref(stopped.TurnOwed) {
		t.Fatalf("after following the note %q with a result for the user, the kept session stopped with no turn owed", note)
	}
	stopped = settleFromApp(app, stopped)

	third := occurrence(first.ID, second.ID)
	working, note = quietOccurrence(third)
	follow(note, false)
	if joinQueue == "false" {
		agent.gone()
		if by := protocol.Deref(showSession(t, cli, string(session)).ClosedBy); by != string(session) {
			t.Fatalf("after following the note %q with nothing for the user, the session was closed by %q, want itself", note, by)
		}
		return
	}
	agent.stops("Nothing to act on.")
	stopped = testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if protocol.Deref(stopped.TurnOwed) || !slices.Contains(queriedIDs(t, cli, ""), string(session)) {
		t.Fatalf("a queue run with nothing for the user stopped as %+v, want it open with no turn owed", stopped)
	}
}

type keptAgent struct {
	takes func()
	stops func(answer string)
	gone  func()
}

func keptAgentOf(w *world, app *testworld.Peer, sigma *fakeagent.AppServer, session string) keptAgent {
	if sigma != nil {
		return keptAgent{
			takes: func() { sigma.Prompted(session) },
			stops: func(answer string) { sigma.Reply(session, answer+" <!-- attn:state=idle -->") },
			gone:  func() { awaitClosed(app, session) },
		}
	}
	claude := w.Launched(session)
	return keptAgent{
		takes: func() { claude.DeliveredPrompt() },
		stops: func(answer string) { claude.Reply(answer + " <!-- attn:state=idle -->") },
		gone:  claude.AwaitGone,
	}
}

func sigmaServerRefusingTheTools(t *testing.T, w *world, app *testworld.Peer) *fakeagent.AppServer {
	t.Helper()
	booting, server := sigmaChat(t, w, app)
	server.RefuseMCPRegistration("McpServerUnreachable")
	if closed := closeFromApp(app, booting); !closed.Accepted {
		t.Fatal(protocol.Deref(closed.Error))
	}
	awaitClosed(app, booting)
	server.AwaitMCPRegistration("attn", false)
	return server
}

// twoQueues is an ordinary agent, a run of an automation that stays out of
// the queue with an agent it delegated to, and a run of one that joins it.
type twoQueues struct {
	ordinary, outsideRun, delegate, joiningRun protocol.SessionID
	outside                                    int
}

func startTwoQueues(t *testing.T, w *world) twoQueues {
	t.Helper()
	app, cli := w.App(), w.Client()
	dir := w.Path("shop")
	ordinary, _, _ := w.RequestSpawn(app, fakeagent.Claude, dir)

	outside := applyAutomation(t, cli, automationJoiningQueue("Triage", "join_queue: false\n", dir))
	joining := applyAutomation(t, cli, automationJoiningQueue("Review", "", dir))
	shown, err := cli.AutomationDefinition(joining.ID)
	if err != nil || !strings.Contains(shown.SpecYaml, "join_queue: true") {
		t.Fatalf("a definition applied without join_queue shows %+v (%v), want join_queue: true", shown, err)
	}

	run := func(id int, request string) protocol.SessionID {
		t.Helper()
		started := testworld.Request(app, protocol.AutomationRunMessage{Cmd: protocol.CmdAutomationRun, DefinitionID: id, RequestID: request},
			protocol.EventAutomationRunResult, automationAnswer[protocol.AutomationRunResultMessage](request))
		if !started.Success || protocol.Deref(started.Run.SessionID) == "" {
			t.Fatalf("running automation %d: %+v", id, started)
		}
		return protocol.Deref(started.Run.SessionID)
	}
	outsideRun, joiningRun := run(outside.ID, "triage"), run(joining.ID, "review")
	request := delegateFrom(string(outsideRun), dir, "Look into the failing payment webhook", fakeagent.Claude)
	request.RequestID = "webhook"
	delegated := testworld.Request(app, request, protocol.EventDelegateResult,
		func(m protocol.DelegateResultMessage) bool { return protocol.Deref(m.RequestID) == "webhook" })
	if !delegated.Success {
		t.Fatalf("delegating from the run: %s", protocol.Deref(delegated.Error))
	}
	delegate := delegated.Result.SessionID
	testworld.AwaitSession(app, string(outsideRun), inAutomationsQueue)
	testworld.AwaitSession(app, string(delegate), func(s protocol.Session) bool {
		return protocol.Deref(s.DispatcherSessionID) == outsideRun && inAutomationsQueue(s)
	})
	return twoQueues{ordinary: ordinary.ID, outsideRun: outsideRun, delegate: delegate, joiningRun: joiningRun, outside: outside.ID}
}

func inAutomationsQueue(s protocol.Session) bool { return protocol.Deref(s.AutomationsQueue) }

func TestAnAutomationThatStaysOutOfTheQueueTakesItsDelegatesIntoTheAutomationsQueue(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	dir := w.Path("shop")
	q := startTwoQueues(t, w)
	outsideRun, delegate := q.outsideRun, q.delegate

	inQueue := func(s protocol.Session) bool { return s.AutomationsQueue == nil }
	want := map[protocol.SessionID]bool{outsideRun: true, delegate: true, q.joiningRun: false, q.ordinary: false}
	listed := func(stage string) {
		t.Helper()
		sessions, err := cli.Query("")
		if err != nil {
			t.Fatal(err)
		}
		for _, s := range sessions {
			if in, named := want[s.ID]; named && protocol.Deref(s.AutomationsQueue) != in {
				t.Errorf("%s: the session list shows %s with automations_queue %v, want %t", stage, s.ID, s.AutomationsQueue, in)
			}
		}
	}
	listed("join_queue false")

	mark := len(app.Log())
	applyAutomation(t, cli, fmt.Sprintf("id: %d\n", q.outside)+automationJoiningQueue("Triage", "join_queue: true\n", dir))
	testworld.AwaitSessionSince(app, mark, string(outsideRun), inQueue)
	testworld.AwaitSessionSince(app, mark, string(delegate), inQueue)
	want[outsideRun], want[delegate] = false, false
	listed("join_queue true")
}

func TestADelegateStaysInTheAutomationsQueueAfterItsRunCloses(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	q := startTwoQueues(t, w)

	closeSession(t, cli, string(q.outsideRun), "the triage is done")
	awaitClosed(app, string(q.outsideRun))
	sessions, err := cli.Query("")
	if err != nil {
		t.Fatal(err)
	}
	i := slices.IndexFunc(sessions, func(s protocol.Session) bool { return s.ID == q.delegate })
	if i < 0 || !inAutomationsQueue(sessions[i]) {
		t.Fatalf("after its run closed, the session list shows the delegate as %+v, want it in the automations queue", sessions)
	}
}

func TestTheSessionsDataSetsTurnsHoldRunsThatJoinTheQueueAndLeaveOutTheAutomationsQueue(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "views_enabled", "true")
	setSetting(t, app, "queue_mode_enabled", "true")
	q := startTwoQueues(t, w)
	for _, id := range []protocol.SessionID{q.ordinary, q.outsideRun, q.delegate, q.joiningRun} {
		if err := cli.UpdateState(protocol.TerminalID(w.Terminal(string(id))), protocol.StateWaitingInput); err != nil {
			t.Fatalf("%s waits for input: %v", id, err)
		}
		testworld.AwaitSession(app, string(id), func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	}

	folder := w.Path("turns")
	view := filepath.Join(folder, "view.md")
	writeViewFolder(t, folder, map[string]string{"view.md": sessionsView})
	if _, err := cli.OpenMarkdown(view, q.ordinary); err != nil {
		t.Fatalf("open: %v", err)
	}
	turns := func(v *protocol.ViewDocument) []string {
		var set struct {
			Turns []struct {
				ID string `json:"id"`
			} `json:"turns"`
		}
		_ = json.Unmarshal([]byte(viewValues(v)["sessions"]), &set)
		var ids []string
		for _, row := range set.Turns {
			ids = append(ids, row.ID)
		}
		slices.Sort(ids)
		return ids
	}
	want := []string{string(q.ordinary), string(q.joiningRun)}
	slices.Sort(want)
	shown := awaitRunTile(app, view, 0, func(v *protocol.ViewDocument) bool { return len(turns(v)) > 0 })
	if got := turns(shown.View); !slices.Equal(got, want) {
		t.Errorf("the Sessions view's turns are %v, want the ordinary agent and the run that joins the queue %v", got, want)
	}
}
