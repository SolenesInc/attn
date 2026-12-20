package daemon_test

import (
	"encoding/json"
	"os"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// heard is the answer a chat's agent read to its permission request, in words both protocols share.
type heard struct {
	allowed   bool
	cancelled bool
	message   string
}

// approvalFake drives one chat path's agent to ask before it runs a call, and reads the answer the agent got.
type approvalFake struct {
	name    string
	harness fakeagent.Harness
	ask     func(t *testing.T, w *world, app *testworld.Peer, session string)
	heard   func(t *testing.T, w *world) heard
}

func approvalFakes() []approvalFake {
	return []approvalFake{
		{
			name:    string(fakeagent.Claude),
			harness: fakeagent.Claude,
			ask: func(t *testing.T, w *world, app *testworld.Peer, session string) {
				requireTalked(t, "a send", talkToChat(app, "clean-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "clean-1", SessionID: protocol.SessionID(session), Text: "clean the build"}))
				w.HeadlessTask().AskToUse(fakeagent.ToolAsk{Name: "Bash", Input: map[string]any{"command": "rm -rf build"}})
			},
			heard: func(t *testing.T, w *world) heard {
				task := w.HeadlessTask()
				response, ok := strings.CutPrefix(task.Prompt, fakeagent.PermissionPrompt)
				if !ok {
					t.Fatalf("the stand-in claude ran %q, want the answer to its can_use_tool", task.Prompt)
				}
				var r struct {
					Behavior  string `json:"behavior"`
					Message   string `json:"message"`
					Interrupt bool   `json:"interrupt"`
				}
				if err := json.Unmarshal([]byte(response), &r); err != nil {
					t.Fatalf("claude's can_use_tool got %s: %v", response, err)
				}
				task.Answer("cleaned")
				return heard{allowed: r.Behavior == "allow", cancelled: r.Interrupt, message: r.Message}
			},
		},
		{
			name:    string(fakeagent.Codex),
			harness: fakeagent.Codex,
			ask: func(t *testing.T, w *world, app *testworld.Peer, session string) {
				requireTalked(t, "a send", talkToChat(app, "ask-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "ask-1", SessionID: protocol.SessionID(session), Text: "ask"}))
				w.AwaitACPRead(acpPrompt)
			},
			heard: func(t *testing.T, w *world) heard {
				var r struct {
					Outcome struct {
						Outcome  string `json:"outcome"`
						OptionID string `json:"optionId"`
					} `json:"outcome"`
				}
				read := w.AwaitACPRead(fakeagent.ACPPermission)
				if err := json.Unmarshal([]byte(read.Text), &r); err != nil {
					t.Fatalf("the agent's request_permission got %s: %v", read.Text, err)
				}
				return heard{allowed: r.Outcome.OptionID == "once", cancelled: r.Outcome.Outcome == "cancelled"}
			},
		},
	}
}

// heldChat is an idle chat with approvals on whose agent asked to run a call, which waits.
func heldChat(t *testing.T, w *world, app *testworld.Peer, fake approvalFake) (string, *chatScreen, chatRow) {
	t.Helper()
	setSetting(t, app, "chat_approvals_enabled", "true")
	session := acpChat(t, w, app, fake.harness, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	asking := len(app.Log())
	fake.ask(t, w, app, session)
	testworld.AwaitSessionSince(app, asking, session, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	screen := watchChat(t, app, session, "screen-"+session, nil)
	call := screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.Approval != nil })
	if call.Approval.State != "waiting" {
		t.Fatalf("the call the agent asked about shows %+v, want it waiting", *call.Approval)
	}
	return session, screen, call
}

func approve(t *testing.T, app *testworld.Peer, session, call, request, choice, words string) protocol.ChatResultMessage {
	t.Helper()
	msg := protocol.ChatApproveMessage{Cmd: protocol.CmdChatApprove, RequestID: request, SessionID: protocol.SessionID(session), Call: call, Choice: protocol.ChatApprovalChoice(choice)}
	if words != "" {
		msg.Words = protocol.Ptr(words)
	}
	return talkToChat(app, request, msg)
}

func person() string {
	if name := strings.TrimSpace(os.Getenv("USER")); name != "" {
		return name
	}
	return "you"
}

func TestAHeldCallKeepsTheSessionPendingApprovalUntilNowLetsTheAgentRunItOnce(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, screen, call := heldChat(t, w, app, fake)

			answering := len(app.Log())
			requireTalked(t, "now", approve(t, app, session, call.ID, "approve-1", "now", ""))
			if got := fake.heard(t, w); !got.allowed || got.cancelled {
				t.Fatalf("after now the agent heard %+v, want its call allowed", got)
			}
			testworld.AwaitSessionSince(app, answering, session, func(s protocol.Session) bool { return s.State != protocol.SessionStatePendingApproval })
			if row := screen.awaitRow(func(r chatRow) bool { return r.ID == call.ID && r.Approval.State != "waiting" }); row.Approval.State != "allowed" || row.Approval.Choice != "now" {
				t.Fatalf("the answered call shows %+v, want it allowed now", *row.Approval)
			}
			requireTalked(t, "the same answer again", approve(t, app, session, call.ID, "approve-1", "now", ""))
			if r := approve(t, app, session, call.ID, "approve-2", "refuse", ""); r.Success {
				t.Fatal("refusing a call already allowed succeeded, want it refused")
			}
		})
	}
}

func TestRefusingAHeldCallTellsTheAgentWhoRefusedItAndTheirWords(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, screen, call := heldChat(t, w, app, fake)

			requireTalked(t, "refuse", approve(t, app, session, call.ID, "refuse-1", "refuse", "use make clean"))
			want := person() + " refused this call and wrote: use make clean. Do not try it again another way. If it is still needed, ask " + person() + " first."
			got := fake.heard(t, w)
			if got.allowed || got.cancelled {
				t.Fatalf("after a refusal the agent heard %+v, want its call refused", got)
			}
			if fake.harness == fakeagent.Codex {
				got.message = w.AwaitACPRead(acpPrompt).Text
			}
			if got.message != want {
				t.Fatalf("the agent read %q with its refusal, want %q", got.message, want)
			}
			row := screen.awaitRow(func(r chatRow) bool { return r.ID == call.ID && r.Approval.State != "waiting" })
			if row.Approval.State != "refused" || row.Approval.Words != "use make clean" {
				t.Fatalf("the refused call shows %+v, want it refused with the words", *row.Approval)
			}
		})
	}
}

func TestStoppingAChatAnswersItsHeldRequestAsCancelled(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, screen, call := heldChat(t, w, app, fake)

			stopping := len(app.Log())
			requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: protocol.SessionID(session)}))
			if got := fake.heard(t, w); got.allowed || !got.cancelled {
				t.Fatalf("after a stop the agent heard %+v, want its request cancelled", got)
			}
			testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			if row := screen.awaitRow(func(r chatRow) bool { return r.ID == call.ID && r.Approval.State != "waiting" }); row.Approval.State != "cancelled" {
				t.Fatalf("the call a stop answered shows %+v, want it cancelled", *row.Approval)
			}
			if r := approve(t, app, session, call.ID, "approve-1", "now", ""); r.Success {
				t.Fatal("allowing a call a stop cancelled succeeded, want it refused")
			}
		})
	}
}

func TestWithApprovalsOffAChatAllowsItsAgentsRequestAtOnce(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session := acpChat(t, w, app, fake.harness, "")
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			asking := len(app.Log())
			fake.ask(t, w, app, session)
			if got := fake.heard(t, w); !got.allowed {
				t.Fatalf("with approvals off the agent heard %+v, want its call allowed", got)
			}
			ended := turnEnded(app, session, asking)
			if ended.State != protocol.SessionStateIdle {
				t.Fatalf("the chat ended its turn %s, want idle", ended.State)
			}
		})
	}
}

func TestARequestHeldThroughADaemonRestartGetsOneAnswerAfterIt(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, _, call := heldChat(t, w, app, fake)

			w.restart()
			app = w.App()
			requireTalked(t, "now after the restart", approve(t, app, session, call.ID, "approve-1", "now", ""))
			if got := fake.heard(t, w); !got.allowed {
				t.Fatalf("after the restart the agent heard %+v, want its call allowed", got)
			}
			testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

			if fake.harness == fakeagent.Claude {
				requireTalked(t, "the next send", talkToChat(app, "next-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "next-1", SessionID: protocol.SessionID(session), Text: "and now?"}))
				if got := w.HeadlessTask(); got.Prompt != "and now?" {
					t.Fatalf("after the answered request claude ran %q, want the next words and no second answer", got.Prompt)
				} else {
					got.Answer("done")
				}
				return
			}
			requireTalked(t, "the next send", talkToChat(app, "next-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "next-1", SessionID: protocol.SessionID(session), Text: "and now?"}))
			w.AwaitACPRead(acpPrompt)
			if n := w.ACPReadCount(fakeagent.ACPPermission); n != 1 {
				t.Fatalf("the agent read %d answers to its one request, want 1", n)
			}
		})
	}
}
