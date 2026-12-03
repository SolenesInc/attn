package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
)

const plugUnreachable = "plug could not start: the model provider is unreachable"

func TestALaunchFailureWakesTheClosedDispatcherWaitingOnThePlot(t *testing.T) {
	w := newWorld(t, fakeagent.Codex, fakeagent.Plug)
	app, cli := w.App(), w.Client()
	awaitHarnessOffered(app, "plug")
	dispatcher := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	first := w.Launched(string(dispatcher.SessionID))
	first.Prompted()
	spawning := w.PauseAt(pausepoint.DelegationSpawning)
	defer w.RefusePlugLaunches(plugUnreachable)()

	request := brief(dispatcher.Directory, "Add a discount field")
	request.Agent = protocol.Ptr("plug")
	request.SourceSessionID = protocol.Ptr(dispatcher.SessionID)
	scoped := cli.WithGardenProfile(protocol.Deref(dispatcher.ProfileID), dispatcher.SessionID)
	operation, err := scoped.StartDelegation(request)
	if err != nil {
		t.Fatal(err)
	}
	spawning.Await()
	pending, err := scoped.DelegationStatus(operation.OperationID)
	if err != nil {
		t.Fatal(err)
	}
	child := protocol.Deref(pending.SeedID)
	set, err := scoped.SeedWait(dispatcher.SeedID, client.SeedWaitOptions{Note: waitNote, In: deadlineBeyondEveryResumeTest, SeedCloses: []string{child}})
	if err != nil {
		t.Fatalf("waiting on %s for %s: %v", dispatcher.SeedID, child, err)
	}
	endsTurnAndCloses(t, w, set, first)
	mark := len(app.Log())
	spawning.Release()

	if failed, err := cli.AwaitDelegation(operation, func(*protocol.DelegationOperation) {}); err != nil || failed.State != protocol.DelegationOperationStateFailed {
		t.Fatalf("the delegation = %+v, %v; want it failed", failed, err)
	}
	resumed := w.Launched(string(dispatcher.SessionID))
	if !resumed.Resumed || !strings.Contains(resumed.DeliveredPrompt(), waitNote) {
		t.Errorf("the dispatcher was relaunched with %q, want it resumed with its wait note", resumed.Argv)
	}
	mail := seedMail(t, cli, string(dispatcher.SessionID), dispatcher.SeedID)
	if !slices.ContainsFunc(mail, func(item protocol.AgentInboxItem) bool { return strings.Contains(item.Content, child) }) {
		t.Errorf("the resumed dispatcher's mailbox for %s holds %+v, want the news about %s", dispatcher.SeedID, mail, child)
	}
	awaitWaitEnded(t, app, mark, dispatcher.SeedID)
	shown := lifeShow(t, cli, child)
	if tender := tenderSessionOf(shown.Seed); tender != "" && !slices.ContainsFunc(w.App().Initial.Sessions, func(s protocol.Session) bool { return s.ID == tender }) {
		t.Errorf("%s is tended by %s, a session attn no longer has", child, tender)
	}
	assertOneFailureNote(t, shown, child, "provider is unreachable", "attn delegate --seed "+child)
}

func assertOneFailureNote(t *testing.T, shown *protocol.SeedShowResult, seed, failure, redelegate string) {
	t.Helper()
	var failures []protocol.SeedNote
	for _, note := range shown.Notes {
		if strings.Contains(note.Body, failure) {
			failures = append(failures, note)
		}
	}
	if len(failures) != 1 || failures[0].Kind != "note" || failures[0].Author.Ref != "attn" || !strings.Contains(failures[0].Body, redelegate) {
		t.Errorf("%s carries the failure notes %+v, want one note by attn naming the failure and %q", seed, failures, redelegate)
	}
}

func TestALaunchFailureBeforeTheTendReachesADispatcherWithNoStake(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	cwd := registerDelegationCaller(t, w, cli, "caller")
	caller := queriedSession(t, cli, "caller")
	request := delegateFrom("caller", cwd, "Add a discount field", fakeagent.Codex)
	request.Label = protocol.Ptr(caller.Label)
	operation, err := cli.StartDelegation(request)
	if err != nil {
		t.Fatal(err)
	}
	failed, err := cli.AwaitDelegation(operation, func(*protocol.DelegationOperation) {})
	if err != nil || failed.State != protocol.DelegationOperationStateFailed || failed.SeedID == nil {
		t.Fatalf("delegating under the caller's own name = %+v, %v; want it failed with a seed", failed, err)
	}
	child := protocol.Deref(failed.SeedID)
	inbox := readInbox(t, cli, "caller", 0).Items
	if !slices.ContainsFunc(inbox, func(item protocol.AgentInboxItem) bool {
		return item.Kind == "garden_seed" && strings.Contains(item.Content, child)
	}) {
		t.Errorf("the caller's inbox holds %+v, want the news of %s's failure note", inbox, child)
	}
	shown := lifeShow(t, cli, child)
	if tenderSessionOf(shown.Seed) != "" {
		t.Errorf("%s is tended by %s after a launch that failed before its tend", child, tenderSessionOf(shown.Seed))
	}
	assertOneFailureNote(t, shown, child, "already used on this desktop", "attn delegate --seed "+child)
}
