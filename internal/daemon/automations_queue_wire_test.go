package daemon_test

import (
	"fmt"
	"os"
	"regexp"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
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
	if prompt := opening(outsideRun); !strings.Contains(prompt, closeWhenDoneLine) || !strings.Contains(prompt, "attn agent close --self") {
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

const inQueueLine = "This run waits for the user in their queue. When you finish, end your turn and do not close yourself"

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
	since := regexp.MustCompile("--since ([0-9]+)")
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
	if !strings.Contains(next, closeWhenDoneLine) || !strings.Contains(next, "attn agent close --self") || strings.Contains(next, inQueueLine) {
		t.Errorf("after the automation left the queue the kept agent read %q, want it told to close itself when it has nothing for the user", next)
	}
}

func TestAnAutomationThatStaysOutOfTheQueueTakesItsDelegatesIntoTheAutomationsQueue(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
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

	inAutomationsQueue := func(s protocol.Session) bool { return protocol.Deref(s.AutomationsQueue) }
	inQueue := func(s protocol.Session) bool { return s.AutomationsQueue == nil }
	testworld.AwaitSession(app, string(outsideRun), inAutomationsQueue)
	testworld.AwaitSession(app, string(delegate), func(s protocol.Session) bool {
		return protocol.Deref(s.DispatcherSessionID) == outsideRun && inAutomationsQueue(s)
	})
	want := map[protocol.SessionID]bool{outsideRun: true, delegate: true, joiningRun: false, ordinary.ID: false}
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
	applyAutomation(t, cli, fmt.Sprintf("id: %d\n", outside.ID)+automationJoiningQueue("Triage", "join_queue: true\n", dir))
	testworld.AwaitSessionSince(app, mark, string(outsideRun), inQueue)
	testworld.AwaitSessionSince(app, mark, string(delegate), inQueue)
	want[outsideRun], want[delegate] = false, false
	listed("join_queue true")
}
