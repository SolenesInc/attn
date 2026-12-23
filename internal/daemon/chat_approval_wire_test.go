package daemon_test

import (
	"encoding/json"
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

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
	name          string
	harness       fakeagent.Harness
	ask           func(t *testing.T, w *world, app *testworld.Peer, session, command string)
	heard         func(t *testing.T, w *world) heard
	reloadOutcome string
	// reason is why the agent says its mode left the call to the user; ACP and attnx have no field for it.
	reason string
	// modes are the permission modes a chat on it offers.
	modes []protocol.ChatPermissionMode
	// prompt and answer name the reads of a stand-in that answers each message by its words: a message, and the answer
	// to its request.
	prompt, answer string
}

const autoModeReason = "Your auto mode rule: rm -rf needs explicit confirmation."

func approvalFakes() []approvalFake {
	return []approvalFake{
		{
			name:          string(fakeagent.Claude),
			harness:       fakeagent.Claude,
			reloadOutcome: "cut_short",
			reason:        autoModeReason,
			modes:         everyPermissionMode,
			ask: func(t *testing.T, w *world, app *testworld.Peer, session, command string) {
				request := uuid.NewString()
				requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "run " + command}))
				w.HeadlessTask().AskToUse(fakeagent.ToolAsk{Name: "Bash", Input: map[string]any{"command": command}, Reason: autoModeReason})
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
			name:          string(fakeagent.Codex),
			harness:       fakeagent.Codex,
			reloadOutcome: "cut_short",
			modes:         everyPermissionMode,
			prompt:        acpPrompt,
			answer:        fakeagent.ACPPermission,
			ask:           asksByWords(acpPrompt),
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
		{
			name:          string(fakeagent.Attnx),
			harness:       fakeagent.Attnx,
			reloadOutcome: "interrupted",
			modes:         []protocol.ChatPermissionMode{protocol.ChatPermissionModeAcceptEdits, protocol.ChatPermissionModeYolo},
			prompt:        fakeagent.AttnxPrompt,
			answer:        fakeagent.AttnxDecide,
			ask:           asksByWords(fakeagent.AttnxPrompt),
			heard: func(t *testing.T, w *world) heard {
				var r struct{ Decision, Words string }
				read := w.AwaitACPRead(fakeagent.AttnxDecide)
				if err := json.Unmarshal([]byte(read.Text), &r); err != nil {
					t.Fatalf("attnx was told %s: %v", read.Text, err)
				}
				return heard{allowed: r.Decision == "allow", cancelled: r.Decision == "cancelled", message: r.Words}
			},
		},
	}
}

// asksByWords sends "ask <command>", and waits until the stand-in read it as prompt.
func asksByWords(prompt string) func(*testing.T, *world, *testworld.Peer, string, string) {
	return func(t *testing.T, w *world, app *testworld.Peer, session, command string) {
		request := uuid.NewString()
		requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "ask " + command}))
		w.AwaitACPRead(prompt)
	}
}

// takesWords has the chat's agent take the words sent to it while it worked, and answer them.
func (f approvalFake) takesWords(t *testing.T, w *world, words string) {
	t.Helper()
	var got string
	if f.harness == fakeagent.Claude {
		task := w.HeadlessTask()
		got = task.Prompt
		task.Answer("read")
	} else {
		got = w.AwaitACPRead(f.prompt).Text
	}
	if got != words {
		t.Fatalf("the agent took %q next, want the words that waited", got)
	}
}

// heldChat is an idle chat whose agent asked to run rm -rf build, which waits.
func heldChat(t *testing.T, w *world, app *testworld.Peer, fake approvalFake) (string, *chatScreen, chatRow) {
	t.Helper()
	session, screen := approvingChat(t, w, app, fake)
	return session, screen, awaitHeld(t, w, app, fake, screen, session, "rm -rf build")
}

// approvingChat is an idle chat, and a screen watching it.
func approvingChat(t *testing.T, w *world, app *testworld.Peer, fake approvalFake) (string, *chatScreen) {
	t.Helper()
	session := acpChat(t, w, app, fake.harness, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	return session, watchChat(t, app, session, "screen-"+session, nil)
}

func setPermissionMode(t *testing.T, app *testworld.Peer, session string, mode protocol.ChatPermissionMode) {
	t.Helper()
	requireTalked(t, "a switch to "+string(mode), askForPermissionMode(app, session, mode))
}

func askForPermissionMode(app *testworld.Peer, session string, mode protocol.ChatPermissionMode) protocol.ChatResultMessage {
	request := uuid.NewString()
	return talkToChat(app, request, protocol.ChatPermissionModeMessage{Cmd: protocol.CmdChatPermissionMode, RequestID: request, SessionID: protocol.SessionID(session), Mode: mode})
}

// askedAbout has the idle chat's agent ask to run command, and returns the call's row once attn answered it or holds it.
// It waits until the chat is idle, since words sent to a run that works join that run.
func askedAbout(t *testing.T, w *world, app *testworld.Peer, fake approvalFake, screen *chatScreen, session, command string) chatRow {
	t.Helper()
	var before []string
	for _, r := range screen.rows {
		before = append(before, r.ID)
	}
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	fake.ask(t, w, app, session, command)
	return screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "call" && r.Subject == command && r.Approval != nil && !slices.Contains(before, r.ID)
	})
}

// awaitHeld has the chat's agent ask to run command and waits until the call waits on a card.
func awaitHeld(t *testing.T, w *world, app *testworld.Peer, fake approvalFake, screen *chatScreen, session, command string) chatRow {
	t.Helper()
	asking := len(app.Log())
	call := askedAbout(t, w, app, fake, screen, session, command)
	if call.Approval.State != "waiting" {
		t.Fatalf("the call to %q shows %+v, want it waiting", command, *call.Approval)
	}
	testworld.AwaitSessionSince(app, asking, session, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	return call
}

func approve(t *testing.T, app *testworld.Peer, session, call, request, choice, words string) protocol.ChatResultMessage {
	t.Helper()
	msg := protocol.ChatApproveMessage{Cmd: protocol.CmdChatApprove, RequestID: request, SessionID: protocol.SessionID(session), Call: call, Choice: protocol.ChatApprovalChoice(choice)}
	if words != "" {
		msg.Words = protocol.Ptr(words)
	}
	return talkToChat(app, request, msg)
}

// allowTheWaitingCall is the person at the chat: the call its agent holds for them gets Now. It returns the call as it
// waited.
func allowTheWaitingCall(t *testing.T, app *testworld.Peer, screen *chatScreen, session string) chatRow {
	t.Helper()
	call := screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "call" && r.Approval != nil && r.Approval.State == "waiting" && !slices.Contains(screen.allowed, r.ID)
	})
	screen.allowed = append(screen.allowed, call.ID)
	if r := approve(t, app, session, call.ID, "allow-"+uuid.NewString(), "now", ""); !r.Success {
		t.Fatalf("allowing %q: %s", call.Subject, protocol.Deref(r.Error))
	}
	return call
}

func person() string {
	if name := strings.TrimSpace(os.Getenv("USER")); name != "" {
		return name
	}
	return "you"
}

func TestAWaitingCallSaysWhyTheAgentsModeLeftItToTheUserWhenTheAgentSays(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, screen, call := heldChat(t, w, app, fake)
			if call.Approval.Reason != fake.reason {
				t.Fatalf("the waiting call says why %q, want %q", call.Approval.Reason, fake.reason)
			}
			requireTalked(t, "now", approve(t, app, session, call.ID, "approve-1", "now", ""))
			fake.heard(t, w)
			if row := screen.awaitRow(func(r chatRow) bool { return r.ID == call.ID && r.Approval.State != "waiting" }); row.Approval.Reason != "" {
				t.Fatalf("the answered call still says why %q, want only a waiting call to", row.Approval.Reason)
			}
		})
	}
}

func TestReloadingAChatInterruptsTheRunWaitingForApproval(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, screen, _ := heldChat(t, w, app, fake)
			reloadChat(t, app, session)
			if end := screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" }); end.Outcome != fake.reloadOutcome {
				t.Fatalf("the run ended as %q, want %q", end.Outcome, fake.reloadOutcome)
			}
			if waiting := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session), Waiting: protocol.Ptr(true)}).Rows; len(waiting) != 0 {
				t.Fatalf("after reload these calls still wait for approval: %+v", waiting)
			}
			mark := sendToChat(t, app, session, "after", "still there?")
			fake.takesWords(t, w, "still there?")
			turnEnded(app, session, mark)
		})
	}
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
			setSetting(t, app, "your_name", "Vic")

			requireTalked(t, "refuse", approve(t, app, session, call.ID, "refuse-1", "refuse", "use make clean"))
			want := "Vic refused this call and wrote: use make clean. Do not try it again another way. If it is still needed, ask Vic first."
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

// OpenCode ends its turn on a refusal and fails the turn's other calls, one of which it may still be asking about.
func TestARefusalInAChatWhoseAgentStopsItsTurnForItReadsOnToTheRefusalsWordsWithNoFailedRun(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.OpenCode, "hello")
	idleRows(t, app, session, 0)
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	screen := watchChat(t, app, session, "screen-"+session, nil)
	w.DropACPReads(acpPrompt)
	refusal := person() + " refused this call and wrote: use make clean. Do not try it again another way. If it is still needed, ask " + person() + " first."

	for _, asked := range []struct {
		ask, refuse, calls string
	}{
		{"ask rm -rf build", "rm -rf build", "call: "},
		{"asks touch a; touch b", "touch a", "work: "},
	} {
		mark := sendToChat(t, app, session, asked.ask, asked.ask)
		w.AwaitACPRead(acpPrompt)
		call := screen.awaitRow(func(r chatRow) bool {
			return r.Subject == asked.refuse && r.Approval != nil && r.Approval.State == "waiting"
		})
		requireTalked(t, "refuse", approve(t, app, session, call.ID, "refuse-"+asked.ask, "refuse", "use make clean"))
		if got := w.AwaitACPRead(acpPrompt).Text; got != refusal {
			t.Fatalf("after a refusal of %q the agent read %q, want %q", asked.ask, got, refusal)
		}
		rows := turnRows(t, app, session, mark)
		began := slices.IndexFunc(rows, func(r chatRow) bool { return r.Text == asked.ask })
		if got, want := rowTexts(rows[began+1:]), []string{asked.calls, "user: " + refusal, "assistant: you said: " + refusal}; !slices.Equal(got, want) {
			t.Fatalf("after a refusal of %q the chat shows %q, want %q", asked.ask, got, want)
		}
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

func TestAStopForARunThatEndedLeavesTheNextRunItsHeldCallAndTheWaitingWords(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, screen, first := heldChat(t, w, app, fake)
			ended := screen.state().StopTarget
			if ended == nil {
				t.Fatal("a chat that works names nothing to stop")
			}
			requireTalked(t, "now", approve(t, app, session, first.ID, "approve-1", "now", ""))
			fake.heard(t, w)
			if idle := screen.awaitState(statusIs(protocol.ChatStatusIdle)); idle.StopTarget != nil {
				t.Fatalf("an idle chat names %+v to stop, want nothing", *idle.StopTarget)
			}

			held := awaitHeld(t, w, app, fake, screen, session, "git status")
			const words = "then read the docs"
			requireTalked(t, "a send while the chat works", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: words, AfterTurn: protocol.Ptr(true)}))
			running := screen.awaitState(func(s protocol.ChatState) bool { return len(s.Inbox) == 1 })
			stop := func(request string, target *protocol.ChatStopTarget) protocol.ChatResultMessage {
				return talkToChat(app, request, protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: request, SessionID: protocol.SessionID(session), Target: target})
			}
			elsewhere := *running.StopTarget
			elsewhere.Conversation = "another conversation"
			for name, target := range map[string]*protocol.ChatStopTarget{"the run that ended": ended, "another conversation": &elsewhere} {
				if r := stop("late-stop", target); r.Success || protocol.Deref(r.Error) == "" {
					t.Fatalf("a stop for %s answered %+v, want it refused", name, r)
				}
			}
			requireTalked(t, "now for the second run", approve(t, app, session, held.ID, "approve-2", "now", ""))
			if got := fake.heard(t, w); !got.allowed || got.cancelled {
				t.Fatalf("after a stop for the run before, the agent heard %+v, want its held call allowed", got)
			}
			fake.takesWords(t, w, words)
			if answered := screen.awaitRow(func(r chatRow) bool { return r.Tag == "user" && r.Text == words }); answered.Entry <= held.Entry {
				t.Fatalf("the waiting words went to the chat at entry %d, want them after the second run's call at %d", answered.Entry, held.Entry)
			}
			if slices.ContainsFunc(screen.rows, func(r chatRow) bool { return r.Event == "interrupted" }) {
				t.Fatalf("the chat shows %q, want no interruption", rowTexts(screen.rows))
			}
		})
	}
}

func TestAStopForTheRunThatWorksStopsItOnceAlsoWhenItIsSentAgainAfterARestart(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, screen, _ := heldChat(t, w, app, fake)
			stop := protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: protocol.SessionID(session), Target: screen.state().StopTarget}
			requireTalked(t, "stop", talkToChat(app, "stop-1", stop))
			if got := fake.heard(t, w); got.allowed || !got.cancelled {
				t.Fatalf("after a stop for its run the agent heard %+v, want its request cancelled", got)
			}
			screen.awaitState(statusIs(protocol.ChatStatusIdle))

			w.restart()
			requireTalked(t, "the same stop after a restart", talkToChat(w.App(), "stop-1", stop))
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
			w.AwaitACPRead(fake.prompt)
			if n := w.ACPReadCount(fake.answer); n != 1 {
				t.Fatalf("the agent read %d answers to its one request, want 1", n)
			}
		})
	}
}

func TestAnInterruptToAChatHoldingARequestAnswersItCancelledAndStartsTheNextTurn(t *testing.T) {
	const words = "Leave the build alone."
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			cli := w.Client()
			registerSessions(t, w, cli, "lead")
			session, screen, call := heldChat(t, w, app, fake)

			interrupting := len(app.Log())
			if sent := sendPeerMessage(t, cli, "lead", session, words, "interrupt"); sent.Status != protocol.AgentMsgStatusInterrupted {
				t.Fatalf("an interrupt to a chat holding a request = %+v, want interrupted", sent)
			}
			if got := fake.heard(t, w); got.allowed || !got.cancelled {
				t.Fatalf("after the interrupt the agent heard %+v, want its request cancelled", got)
			}
			if row := screen.awaitRow(func(r chatRow) bool { return r.ID == call.ID && r.Approval.State != "waiting" }); row.Approval.State != "cancelled" {
				t.Fatalf("the call the interrupt answered shows %+v, want it cancelled", *row.Approval)
			}
			testworld.AwaitSessionSince(app, interrupting, session, func(s protocol.Session) bool { return s.State != protocol.SessionStatePendingApproval })
			if fake.harness == fakeagent.Claude {
				next := w.HeadlessTask()
				if !strings.Contains(next.Prompt, words) {
					t.Fatalf("after the interrupt Claude took %q, want the interrupt's message", next.Prompt)
				}
				next.Answer("leaving it alone")
				return
			}
			if got := w.AwaitACPRead(fake.prompt).Text; !strings.Contains(got, words) {
				t.Fatalf("after the interrupt the chat took %q, want the interrupt's message", got)
			}
		})
	}
}
