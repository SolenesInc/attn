package daemon_test

import (
	"encoding/json"
	"fmt"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

var everyPermissionMode = []protocol.ChatPermissionMode{protocol.ChatPermissionModeAcceptEdits, protocol.ChatPermissionModeAuto, protocol.ChatPermissionModeYolo}

func (s *chatScreen) awaitPermission(mode protocol.ChatPermissionMode, modes ...protocol.ChatPermissionMode) {
	s.t.Helper()
	for {
		if s.held != nil {
			var state struct {
				Permission protocol.ChatPermission `json:"permission"`
			}
			data, err := json.Marshal(s.held["state"])
			if err != nil {
				s.t.Fatal(err)
			}
			if err := json.Unmarshal(data, &state); err != nil {
				s.t.Fatal(err)
			}
			if state.Permission.Mode == mode && slices.Equal(state.Permission.Modes, modes) {
				return
			}
		}
		s.next()
	}
}

func TestAChatNoOneSetAModeForIsOnYoloAndRunsWhatItsAgentAsksAbout(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session := acpChat(t, w, app, fake.harness, "")
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			screen := watchChat(t, app, session, "screen", nil)
			screen.awaitPermission(protocol.ChatPermissionModeYolo, fake.modes...)

			fake.ask(t, w, app, session, "rm -rf build")
			if fake.harness == fakeagent.Attnx {
				ran := screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.Status == "done" })
				if ran.Approval != nil {
					t.Fatalf("the call that ran shows the approval %+v, want none: attnx asks about nothing on YOLO", *ran.Approval)
				}
				return
			}
			if got := fake.heard(t, w); !got.allowed {
				t.Fatalf("the agent heard %+v, want its call allowed with nobody asked", got)
			}
		})
	}
}

func TestALaunchThatSaysWhetherItWantsYoloStartsItsChatInThatModeAndKeepsAPickMadeSince(t *testing.T) {
	for _, c := range []struct {
		harness fakeagent.Harness
		yolo    bool
		want    protocol.ChatPermissionMode
		modes   []protocol.ChatPermissionMode
	}{
		{fakeagent.Codex, false, protocol.ChatPermissionModeAcceptEdits, everyPermissionMode},
		{fakeagent.Codex, true, protocol.ChatPermissionModeYolo, everyPermissionMode},
		{fakeagent.Pi, false, protocol.ChatPermissionModeYolo, []protocol.ChatPermissionMode{protocol.ChatPermissionModeYolo}},
	} {
		t.Run(fmt.Sprintf("%s yolo %t", c.harness, c.yolo), func(t *testing.T) {
			w := newWorld(t, c.harness)
			app := w.App()
			turnChatsOn(t, app, c.harness)
			session := w.Spawn(app, c.harness, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.YoloMode = protocol.Ptr(c.yolo) })
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			watchChat(t, app, session, "screen", nil).awaitPermission(c.want, c.modes...)
			if c.harness == fakeagent.Pi {
				return
			}

			setPermissionMode(t, app, session, protocol.ChatPermissionModeAuto)
			w.restart()
			app = w.App()
			requireTalked(t, "a send", talkToChat(app, "after", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "after", SessionID: protocol.SessionID(session), Text: "go on"}))
			watchChat(t, app, session, "after-restart", nil).awaitPermission(protocol.ChatPermissionModeAuto, c.modes...)
		})
	}
}

func TestAFailedChatLaunchStartsOnTheHarnessAndInTheModeItsChangeAsksFor(t *testing.T) {
	for _, to := range []chatFake{acpChatFake(fakeagent.Codex), claudeChatFake()} {
		t.Run(to.name, func(t *testing.T) {
			w := newWorld(t, fakeagent.Codex, fakeagent.Claude)
			app := w.App()
			turnChatsOn(t, app, fakeagent.Codex)
			broken := filepath.Join(t.TempDir(), "codex-acp")
			if err := fakeagent.WriteExecutable(broken, []byte("#!/no/such/interpreter\n"), 0o700); err != nil {
				t.Fatal(err)
			}
			setSetting(t, app, "codex_chat_executable", broken)
			id := sendSpawn(t, app, fakeagent.Codex, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.YoloMode = protocol.Ptr(false) })
			testworld.AwaitSession(app, id, func(s protocol.Session) bool { return strings.Contains(launchShape(s.Launch), ":failed(") })
			awaitSpawnResult(app, id)

			setSetting(t, app, "codex_chat_executable", "")
			mark := len(app.Log())
			request := uuid.NewString()
			retried := testworld.Request(app, protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, RequestID: request, SessionID: protocol.SessionID(id), Choices: &protocol.LaunchChoices{Agent: to.name, YoloMode: protocol.Ptr(true)}},
				protocol.EventRetryLaunchResult, func(r protocol.RetryLaunchResultMessage) bool { return r.RequestID == request })
			if !retried.Success {
				t.Fatalf("retry_launch on %s = %q, want it started", to.name, protocol.Deref(retried.Error))
			}
			testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool {
				return s.State == protocol.SessionStateIdle && string(s.Agent) == to.name
			})
			screen := watchChat(t, app, id, "screen", nil)
			screen.awaitPermission(protocol.ChatPermissionModeYolo, everyPermissionMode...)
			requireTalked(t, "a send", talkToChat(app, "first", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "first", SessionID: protocol.SessionID(id), Text: "go on"}))
			if got := to.prompted(t, w, id); got != "go on" {
				t.Fatalf("%s read %q, want the words sent to the chat", to.name, got)
			}
		})
	}
}

func TestSwitchingAChatToYoloRunsTheCallThatWaits(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, screen, call := heldChat(t, w, app, fake)
			screen.awaitPermission(protocol.ChatPermissionModeAcceptEdits, fake.modes...)

			setPermissionMode(t, app, session, protocol.ChatPermissionModeYolo)
			if got := fake.heard(t, w); !got.allowed {
				t.Fatalf("the agent heard %+v, want its waiting call allowed", got)
			}
			screen.awaitRow(func(r chatRow) bool { return r.ID == call.ID && r.Approval.State == "allowed" })
		})
	}
}

func TestAChatsModeReachesItsWorkingAgentInTheAgentsWordAndSurvivesARestart(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	codex := approvalFakes()[1]
	session, screen, _ := heldChat(t, w, app, codex)
	if got := w.AwaitACPRead(fakeagent.ACPModeSet).Text; got != "workspace-write" {
		t.Fatalf("Codex was put in %q for Accept edits, want workspace-write", got)
	}
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAuto)
	if got := w.AwaitACPRead(fakeagent.ACPModeSet).Text; got != "agent" {
		t.Fatalf("Codex was put in %q for Auto while its call waits, want agent", got)
	}
	screen.awaitPermission(protocol.ChatPermissionModeAuto, everyPermissionMode...)

	w.restart()
	watchChat(t, w.App(), session, "after-restart", nil).awaitPermission(protocol.ChatPermissionModeAuto, everyPermissionMode...)
}

func TestAcceptEditsPutsOpenCodeInTheAgentAttnAddsToIt(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.OpenCode, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	request := uuid.NewString()
	requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "find the flaky test"}))
	if got := w.AwaitACPRead(fakeagent.ACPModeSet).Text; got != "accept-edits" {
		t.Fatalf("OpenCode was put in %q for Accept edits, want accept-edits", got)
	}
}

func TestACallASubagentAsksAboutAfterTheTurnWaitsOnACard(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	opencode := approvalFakes()[1]
	opencode.harness = fakeagent.OpenCode
	session, screen := approvingChat(t, w, app, opencode)
	mark := sendToChat(t, app, session, "words-1", "ask-later rm -rf build")
	call := screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.Approval != nil && r.Approval.State == "waiting" })
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	if r := approve(t, app, session, call.ID, "allow-1", "now", ""); !r.Success {
		t.Fatalf("allowing the subagent's call: %s", protocol.Deref(r.Error))
	}
	if got := opencode.heard(t, w); !got.allowed {
		t.Fatalf("the subagent heard %+v, want its call allowed", got)
	}
}

func TestAChatRefusesAModeItsHarnessDoesNotHave(t *testing.T) {
	for _, c := range []struct {
		harness fakeagent.Harness
		asked   protocol.ChatPermissionMode
		says    string
	}{
		{fakeagent.OpenCode, protocol.ChatPermissionModeAuto, "OpenCode has no Auto: pick Accept edits or YOLO"},
		{fakeagent.Pi, protocol.ChatPermissionModeAcceptEdits, "Pi has no Accept edits: pick YOLO"},
	} {
		t.Run(string(c.harness), func(t *testing.T) {
			w := newWorld(t, c.harness)
			app := w.App()
			session := acpChat(t, w, app, c.harness, "")
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			if r := askForPermissionMode(app, session, c.asked); r.Success || !strings.Contains(protocol.Deref(r.Error), c.says) {
				t.Fatalf("a switch to %s was answered %+v, want it refused with %q", c.asked, r, c.says)
			}
		})
	}
}

func TestAChatSwitchedToAHarnessWithoutItsModeUsesOneThatAsksAndHasItsModeAgainOnceBack(t *testing.T) {
	w := newWorld(t, fakeagent.Codex, fakeagent.OpenCode)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Codex, "find the flaky test")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAuto)

	switchTo(t, app, session, "model-1", fakeagent.OpenCode, "opencode/big-pickle")
	screen := watchChat(t, app, session, "screen", nil)
	screen.awaitPermission(protocol.ChatPermissionModeAcceptEdits, protocol.ChatPermissionModeAcceptEdits, protocol.ChatPermissionModeYolo)
	screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "notice" && strings.Contains(r.Text, "OpenCode has no Auto, so this chat uses Accept edits")
	})

	switchTo(t, app, session, "model-2", fakeagent.Codex, "gpt-6.2-astra")
	screen.awaitPermission(protocol.ChatPermissionModeAuto, everyPermissionMode...)
}
