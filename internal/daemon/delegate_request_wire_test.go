package daemon_test

import (
	"encoding/json"
	"os"
	"strings"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAMalformedDelegationIsRefusedAndLeavesNoOperation(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()
	if saved := savePreferences(w.App(), buildRole()); !saved.Success {
		t.Fatalf("saving the build role: %s", protocol.Deref(saved.Error))
	}
	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, row := range []struct {
		name    string
		edit    func(*protocol.DelegateMessage)
		refusal string
	}{
		{"a blank brief", func(m *protocol.DelegateMessage) { m.Assignment.Brief = protocol.Ptr(" ") }, "new assignment requires a non-empty brief"},
		{"a new assignment naming a seed", func(m *protocol.DelegateMessage) { m.Assignment.SeedID = protocol.Ptr("s-one") }, "new assignment requires"},
		{"a new assignment with a handover", func(m *protocol.DelegateMessage) { m.Assignment.Handover = &protocol.DelegateHandover{} }, "new assignment requires"},
		{"a seed assignment without a seed", func(m *protocol.DelegateMessage) {
			m.Assignment = protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindSeed}
		}, "seed assignment requires seed_id"},
		{"a choice without a role", func(m *protocol.DelegateMessage) { m.Choice = protocol.Ptr("deep") }, "choice requires role"},
		{"a role and the fallback", func(m *protocol.DelegateMessage) { m.Role = protocol.Ptr("build"); m.Fallback = protocol.Ptr(true) }, "role and fallback cannot be combined"},
		{"a reuse with a path", func(m *protocol.DelegateMessage) {
			m.Checkout = &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindReuse, Branch: "main", Path: protocol.Ptr("/tmp/w")}
		}, "reuse checkout accepts branch only"},
		{"a new worktree without a base", func(m *protocol.DelegateMessage) {
			m.Checkout = &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindNewWorktree, Branch: "feature"}
		}, "new worktree requires an explicit from ref"},
		{"an existing branch with a base", func(m *protocol.DelegateMessage) {
			m.Checkout = &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindExistingBranchWorktree, Branch: "feature", From: protocol.Ptr("main")}
		}, "existing branch worktree does not accept from"},
		{"a role nobody configured", func(m *protocol.DelegateMessage) { m.Role = protocol.Ptr("missing") }, `role "missing" is unavailable`},
		{"a request id in the operation namespace", func(m *protocol.DelegateMessage) { m.RequestID = "op-mine" }, "request_id uses reserved operation prefix op-"},
	} {
		request := brief(cwd, "Do the work")
		request.RequestID = "malformed-" + strings.ReplaceAll(row.name, " ", "-")
		request.Agent = protocol.Ptr("codex")
		row.edit(&request)
		if operation, err := cli.StartDelegation(request); err == nil || !strings.Contains(err.Error(), row.refusal) {
			t.Errorf("%s: delegating = %+v, %v; want the refusal %q", row.name, operation, err, row.refusal)
		}
		if operation, err := cli.DelegationStatus(request.RequestID); err == nil {
			t.Errorf("%s: the refused request left operation %+v", row.name, operation)
		}
	}
	if sessions, err := cli.Query(""); err != nil || len(sessions) != 0 {
		t.Errorf("refused delegations left sessions %+v, %v", sessions, err)
	}
}

func TestADelegationWithARetiredFieldIsRefusedByNameAndStartsNothing(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, field := range []string{"sandbox_mode", "worktree"} {
		request := map[string]any{
			"cmd": protocol.CmdDelegate, "request_id": "retired-" + field, "cwd": cwd, "agent": "codex", field: "read-only",
			"assignment": map[string]any{"kind": "new", "brief": "Do the work"},
		}
		conn, err := w.DialUnix()
		if err != nil {
			t.Fatal(err)
		}
		defer conn.Close()
		if err := json.NewEncoder(conn).Encode(request); err != nil {
			t.Fatal(err)
		}
		var answer protocol.Response
		if err := json.NewDecoder(conn).Decode(&answer); err != nil {
			t.Fatal(err)
		}
		want := `delegate field "` + field + `" is retired`
		if answer.Ok || !strings.Contains(protocol.Deref(answer.Error), want) {
			t.Errorf("delegating with %s = %+v; want it refused with %q", field, answer, want)
		}
		if operation, err := w.Client().DelegationStatus("retired-" + field); err == nil {
			t.Errorf("the refused request with %s left operation %+v", field, operation)
		}
	}
}

func TestAnAppThatChangesItsProfileStillHearsHowItsDelegationEnds(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(cwd, "trusted")
	other := createProfile(app, "Side")
	request := brief(cwd, "Do the work")
	request.RequestID = "across-profiles"
	request.Agent = protocol.Ptr("codex")

	boot := w.HoldNextBoot()
	app.Send(request)
	boot.Await()
	selectProfile(app, string(other.ID))
	boot.Release()

	reply := testworld.Await(app, protocol.EventDelegateResult, func(m protocol.DelegateResultMessage) bool {
		return protocol.Deref(m.RequestID) == request.RequestID
	})
	if !reply.Success || reply.Result == nil {
		t.Errorf("the app that changed its profile heard %+v; want its delegate started", reply)
	}
}

func TestRetryingADelegationConvergesOnOneOperation(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(cwd, "trusted")
	request := brief(cwd, "Do the work once")
	request.RequestID = "stable-request"
	request.Agent = protocol.Ptr("codex")

	operations := make([]*protocol.DelegationOperation, 4)
	failures := make([]error, len(operations))
	var retries sync.WaitGroup
	for i := range operations {
		retries.Go(func() { operations[i], failures[i] = w.Client().StartDelegation(request) })
	}
	retries.Wait()
	for i, operation := range operations {
		if failures[i] != nil || operation.OperationID != operations[0].OperationID || operation.SessionID != operations[0].SessionID {
			t.Fatalf("concurrent retries diverged: %+v, %v; first %+v", operation, failures[i], operations[0])
		}
	}
	result, err := cli.Delegate(request)
	if err != nil || result.SessionID != operations[0].SessionID {
		t.Fatalf("a sequential retry = %+v, %v; want the accepted operation's session %s", result, err, operations[0].SessionID)
	}
	w.Launched(string(result.SessionID))
	if shown, err := cli.SeedShow("", result.SeedID); err != nil || tenderSessionOf(shown.Seed) != result.SessionID {
		t.Errorf("the converged delegation's seed is %+v, %v; want it tended by %s", shown, err, result.SessionID)
	}

	changed := brief(cwd, "Do different work")
	changed.RequestID = request.RequestID
	changed.Agent = request.Agent
	if conflicting, err := cli.StartDelegation(changed); err == nil || !strings.Contains(err.Error(), "delegation request id already has different inputs") {
		t.Fatalf("reusing the request id with a different brief = %+v, %v; want the conflict refused", conflicting, err)
	}
	if sessions, err := cli.Query(""); err != nil || len(sessions) != 1 || sessions[0].ID != result.SessionID {
		t.Fatalf("after the conflicting retry the sessions are %+v, %v; want only %s", sessions, err, result.SessionID)
	}

	failing := brief(cwd, "Fail once")
	failing.RequestID = "failing-request"
	failing.Agent = protocol.Ptr("missing-agent")
	if _, err := cli.Delegate(failing); err == nil || !strings.Contains(err.Error(), `agent "missing-agent" is not available`) {
		t.Fatalf("delegating to an agent that does not exist = %v", err)
	}
	failed, err := cli.DelegationStatus("failing-request")
	if err != nil {
		t.Fatal(err)
	}
	if retried, err := cli.StartDelegation(failing); err != nil || retried.OperationID != failed.OperationID || retried.State != protocol.DelegationOperationStateFailed {
		t.Errorf("retrying the failed delegation = %+v, %v; want failed operation %s back", retried, err, failed.OperationID)
	}

	if sessions, err := cli.Query(""); err != nil || len(sessions) != 1 || sessions[0].ID != result.SessionID {
		t.Errorf("sessions after the retries are %+v, %v; want only delegate %s", sessions, err, result.SessionID)
	}
}
