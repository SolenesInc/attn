package daemon_test

import (
	"encoding/json"
	"os"
	"slices"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func sendDesktopRename(app *testworld.Peer, desktopID, name string) (request string) {
	app.T.Helper()
	request = uuid.NewString()
	app.Send(protocol.DesktopRenameMessage{Cmd: protocol.CmdDesktopRename, RequestID: request, DesktopID: desktopID, Name: name})
	return request
}

func answersIn(log []json.RawMessage, events ...string) []string {
	var answers []string
	for _, raw := range log {
		var answer struct {
			Event string `json:"event"`
		}
		if json.Unmarshal(raw, &answer) == nil && slices.Contains(events, answer.Event) {
			answers = append(answers, answer.Event)
		}
	}
	return answers
}

func TestADesktopChangeFinishesBeforeTheClientsNextCommandRuns(t *testing.T) {
	w := newWorld(t)
	app, other := w.App(), w.App()
	desktop := createDesktop(app, app.SelectedProfile())
	renaming := w.PauseAt(pausepoint.ProfileActionRan)

	first := sendDesktopRename(app, desktop.ID, "Orders")
	renaming.Await()
	app.Send(protocol.SupportSnapshotMessage{Cmd: protocol.CmdSupportSnapshot, RequestID: "after-rename"})
	other.Sync()
	if len(answersIn(app.Log(), protocol.EventSupportSnapshotResult)) != 0 {
		t.Error("the command sent after a rename was answered while the rename still ran")
	}
	mark := len(app.Log())
	renaming.Release()

	if renamed := testworld.AwaitSince(app, mark, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool { return m.RequestID == first }); !renamed.Success {
		t.Fatalf("rename: %s", protocol.Deref(renamed.Error))
	}
	testworld.AwaitSince(app, mark, protocol.EventSupportSnapshotResult, func(m protocol.SupportSnapshotResultMessage) bool { return m.RequestID == "after-rename" })
	inOrder := []string{protocol.EventProfileActionResult, protocol.EventSupportSnapshotResult}
	if answers := answersIn(app.Log()[mark:], inOrder...); !slices.Equal(answers, inOrder) {
		t.Errorf("a rename and the command sent after it were answered in the order %v", answers)
	}
}

func TestStartingAnAutomationHoldsUpNoOtherCommandOfItsClient(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	if err := os.MkdirAll(w.Path("check"), 0o755); err != nil {
		t.Fatal(err)
	}
	applied := applyAutomation(t, cli, manualAutomation(w, "Check locally."))
	starting := w.PauseAt(pausepoint.AutomationRunReserved)

	app.Send(protocol.AutomationRunMessage{Cmd: protocol.CmdAutomationRun, DefinitionID: applied.ID, RequestID: "slow"})
	starting.Await()
	createDesktop(app, app.SelectedProfile())
	starting.Release()
	testworld.Await(app, protocol.EventAutomationRunResult, func(m protocol.AutomationRunResultMessage) bool {
		return protocol.Deref(m.RequestID) == "slow"
	})
}

func TestCommandsForATerminalWaitForItsReviveWhileTheClientsOtherCommandsGoOn(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := w.Launched(session)
	app.TypeLine(session, "add a discount field to checkout")
	agent.Prompted()
	agent.Reply("Done here. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	w.stop()
	opening := w.PauseAt(pausepoint.AttachRevivePending)
	w.startHoldingRevives()
	app = w.App()
	terminal := protocol.TerminalID(app.Terminal(session))
	app.Send(protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: terminal,
		AttachPolicy: protocol.Ptr(protocol.AttachPolicyRevive), Cols: protocol.Ptr(100), Rows: protocol.Ptr(30)})
	opening.Await()
	app.Send(protocol.GetScreenSnapshotMessage{Cmd: protocol.CmdGetScreenSnapshot, ID: terminal})
	createDesktop(app, app.SelectedProfile())
	if len(answersIn(app.Log(), protocol.EventGetScreenSnapshotResult)) != 0 {
		t.Error("a screen was read before the revive sent ahead of it had finished")
	}
	opening.Release()

	testworld.Await(app, protocol.EventGetScreenSnapshotResult, func(m protocol.GetScreenSnapshotResultMessage) bool { return m.ID == terminal })
	if len(answersIn(app.Log(), protocol.EventAttachResult)) == 0 {
		t.Error("a screen was read before the revive sent ahead of it was answered")
	}
}
