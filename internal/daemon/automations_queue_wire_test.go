package daemon_test

import (
	"fmt"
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
