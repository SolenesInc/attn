package daemon_test

import (
	"slices"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

// nextApprovalPush skips clears and other notes until the phone gets the push for the call session waits on.
func (p *pushedPhone) nextApprovalPush(session string) testworld.PushNote {
	p.t.Helper()
	for {
		select {
		case push := <-p.cloud.Pushes():
			if push.Silent {
				continue
			}
			note, err := p.phone.OpenPush(push)
			if err != nil {
				p.t.Fatalf("the phone could not open its push: %v", err)
			}
			if note.Kind == "needs_approval" && note.SessionID == session {
				return note
			}
		case <-time.After(fakeagent.HangGuard):
			p.t.Fatalf("no needs_approval push for %s reached the Cloud Relay within fakeagent.HangGuard=%s", session, fakeagent.HangGuard)
		}
	}
}

func approveFromPhone(t *testing.T, phone *testPhone, session string, note testworld.PushNote, choice homegateway.HomeGatewayChatApprovalChoice, patterns []string, words string) homegateway.HomeGatewayChatApproveResult {
	t.Helper()
	command := homegateway.HomeGatewayChatApprove{Cmd: "chat_approve", RequestID: "phone-" + note.Approval.Call, SessionID: session, Call: note.Approval.Call, Choice: choice, Patterns: patterns}
	if words != "" {
		command.Words = protocol.Ptr(words)
	}
	phone.send(command)
	var result homegateway.HomeGatewayChatApproveResult
	phone.next("chat_approve_result", &result)
	if result.RequestID != command.RequestID {
		t.Fatalf("chat_approve_result answers %q, want %q", result.RequestID, command.RequestID)
	}
	return result
}

func requireApprovalPush(t *testing.T, note testworld.PushNote, call chatRow) {
	t.Helper()
	text := call.Subject
	if text == "" {
		text = call.Summary
	}
	if !note.InlineReply || note.Truncated || note.Approval == nil || note.Approval.Call != call.ID || note.Approval.Partial || note.Text != text {
		t.Fatalf("the push for the call to %q = %+v approval %+v, want inline_reply naming call %s with %q as text", text, note, note.Approval, call.ID, text)
	}
	var want []string
	if call.Approval.Pick != nil && *call.Approval.Pick < len(call.Approval.Choices) {
		want = shownChoices(call)[*call.Approval.Pick]
	}
	if !slices.Equal(note.Approval.Patterns, want) {
		t.Fatalf("the push for the call to %q carries patterns %q, want the card's pick %q", call.Subject, note.Approval.Patterns, want)
	}
}

func TestEachActionOnAChatsApprovalPushAnswersItsCallThroughTheHomeGateway(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w, app, _, pushed := phonePushWorldRunning(t, true, true, pairHybrid, fake.harness)
			session, screen := approvingChat(t, w, app, fake)
			phone, _ := welcomedPhone(t, w, app.SelectedProfile())

			status := awaitHeld(t, w, app, fake, screen, session, "git status")
			note := pushed.nextApprovalPush(session)
			requireApprovalPush(t, note, status)
			if r := approveFromPhone(t, phone, session, note, homegateway.HomeGatewayChatApprovalChoiceNow, nil, ""); r.Error != nil {
				t.Fatalf("now from the phone answered %q", *r.Error)
			}
			requireHeardAllowed(t, w, fake, "after now from the phone")
			if row := screen.awaitRow(func(r chatRow) bool { return r.ID == status.ID && r.Approval.State != "waiting" }); row.Approval.Choice != "now" {
				t.Fatalf("the call the phone allowed shows %+v, want it allowed now", *row.Approval)
			}

			pushCall := awaitHeld(t, w, app, fake, screen, session, "git push origin main")
			note = pushed.nextApprovalPush(session)
			requireApprovalPush(t, note, pushCall)
			if len(note.Approval.Patterns) == 0 {
				t.Fatalf("the push for git push offers no patterns, want the card's pick")
			}
			if r := approveFromPhone(t, phone, session, note, homegateway.HomeGatewayChatApprovalChoiceAlways, note.Approval.Patterns, ""); r.Error != nil {
				t.Fatalf("always from the phone answered %q", *r.Error)
			}
			requireHeardAllowed(t, w, fake, "after always from the phone")
			rules := approvalRules(t, app)
			if len(rules) != 1 || rules[0].Pattern != note.Approval.Patterns[0] || rules[0].Scope != protocol.ApprovalRuleScopeAlways {
				t.Fatalf("after always from the phone the profile has rules %+v, want one always rule for %q", rules, note.Approval.Patterns)
			}

			for _, words := range []string{"use make clean", ""} {
				refused := awaitHeld(t, w, app, fake, screen, session, "rm -rf build")
				note = pushed.nextApprovalPush(session)
				requireApprovalPush(t, note, refused)
				if r := approveFromPhone(t, phone, session, note, homegateway.HomeGatewayChatApprovalChoiceRefuse, nil, words); r.Error != nil {
					t.Fatalf("refuse from the phone answered %q", *r.Error)
				}
				got := fake.heard(t, w)
				if got.allowed || got.cancelled {
					t.Fatalf("after refuse from the phone the agent heard %+v, want its call refused", got)
				}
				if fake.harness == fakeagent.Codex {
					got.message = w.AwaitACPRead(acpPrompt).Text
				}
				want := person() + " refused this call. Do not try it again another way. If it is still needed, ask " + person() + " first."
				if words != "" {
					want = person() + " refused this call and wrote: " + words + ". Do not try it again another way. If it is still needed, ask " + person() + " first."
				}
				if got.message != want {
					t.Fatalf("the agent read %q with the phone's refusal, want %q", got.message, want)
				}
			}
		})
	}
}

func TestAPhoneCannotAnswerACallOfAnotherProfilesChat(t *testing.T) {
	fake := approvalFakeOf(fakeagent.Claude)
	w, app, _, pushed := phonePushWorldRunning(t, true, true, pairHybrid, fake.harness)
	session, screen := approvingChat(t, w, app, fake)
	call := awaitHeld(t, w, app, fake, screen, session, "git status")
	note := pushed.nextApprovalPush(session)

	elsewhere, _ := welcomedPhone(t, w, string(createProfile(app, "Elsewhere").ID))
	if r := approveFromPhone(t, elsewhere, session, note, homegateway.HomeGatewayChatApprovalChoiceNow, nil, ""); r.Error == nil {
		t.Fatal("a phone of another profile allowed the call, want it refused")
	}
	if row := screen.awaitRow(func(r chatRow) bool { return r.ID == call.ID }); row.Approval.State != "waiting" {
		t.Fatalf("after another profile's phone answered, the call shows %+v, want it still waiting", *row.Approval)
	}
}

func TestWhenThePhoneAnswersOneOfTwoWaitingCallsItGetsAPushForTheOther(t *testing.T) {
	fake := approvalFakeOf(fakeagent.Codex)
	w, app, _, pushed := phonePushWorldRunning(t, true, true, pairHybrid, fake.harness)
	session, screen := approvingChat(t, w, app, fake)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())

	request := uuid.NewString()
	requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "asks git status; git log"}))
	waiting := func(subject string) chatRow {
		return screen.awaitRow(func(r chatRow) bool {
			return r.Tag == "call" && r.Subject == subject && r.Approval != nil && r.Approval.State == "waiting"
		})
	}
	status, log := waiting("git status"), waiting("git log")

	note := pushed.nextApprovalPush(session)
	requireApprovalPush(t, note, status)
	if r := approveFromPhone(t, phone, session, note, homegateway.HomeGatewayChatApprovalChoiceNow, nil, ""); r.Error != nil {
		t.Fatalf("now from the phone answered %q", *r.Error)
	}
	note = pushed.nextApprovalPush(session)
	requireApprovalPush(t, note, log)
	if r := approveFromPhone(t, phone, session, note, homegateway.HomeGatewayChatApprovalChoiceNow, nil, ""); r.Error != nil {
		t.Fatalf("now from the phone answered %q", *r.Error)
	}
	if row := screen.awaitRow(func(r chatRow) bool { return r.ID == log.ID && r.Approval.State != "waiting" }); row.Approval.Choice != "now" {
		t.Fatalf("the second call the phone allowed shows %+v, want it allowed now", *row.Approval)
	}
}

func TestAReleasedApprovalPushIsNotSentAgainWhenAnotherWaitingCallIsAnswered(t *testing.T) {
	fake := approvalFakeOf(fakeagent.Codex)
	w, app, cli, pushed := phonePushWorldRunning(t, true, true, pairHybrid, fake.harness)
	setSetting(t, app, "asks_enabled", "true")
	h := &holdWorld{world: w, app: app, cli: cli, phone: pushed}
	session, screen := approvingChat(t, w, app, fake)

	h.typeAtTheComputer()
	request := uuid.NewString()
	requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "asks git status; git log"}))
	waiting := func(subject string) chatRow {
		return screen.awaitRow(func(r chatRow) bool {
			return r.Tag == "call" && r.Subject == subject && r.Approval != nil && r.Approval.State == "waiting"
		})
	}
	status, log := waiting("git status"), waiting("git log")
	h.awaitHeld()
	h.expectNothing()
	h.advance(holdIdleLimit)
	requireApprovalPush(t, pushed.nextApprovalPush(session), status)

	if r := approve(t, app, session, log.ID, uuid.NewString(), "now", ""); r.Failure != nil {
		t.Fatalf("now at the computer answered %q", testworld.Refusal(r))
	}
	h.ask("reviewer", "Ship it?")
	pushed.expect("ask", "Ship it?")
}

func TestThePushForACommandLongerThanItShowsOffersRefuseAlone(t *testing.T) {
	fake := approvalFakeOf(fakeagent.Codex)
	w, app, _, pushed := phonePushWorldRunning(t, true, true, pairHybrid, fake.harness)
	session, screen := approvingChat(t, w, app, fake)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())

	command := "git status\nrm -rf build"
	request := uuid.NewString()
	requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "ask " + command}))
	call := screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "call" && r.Approval != nil && r.Approval.State == "waiting"
	})
	if call.Subject != "git status" || call.Approval.Command != command {
		t.Fatalf("the waiting call shows subject %q and command %q, want the first line and the whole command %q", call.Subject, call.Approval.Command, command)
	}
	note := pushed.nextApprovalPush(session)
	if note.Approval == nil || note.Approval.Call != call.ID || !note.Approval.Partial || len(note.Approval.Patterns) != 0 || note.Text != "git status\nLonger than shown: open attn to read all of it." {
		t.Fatalf("the push for a command longer than it shows = %q approval %+v, want it partial with no patterns and saying so", note.Text, note.Approval)
	}
	if r := approveFromPhone(t, phone, session, note, homegateway.HomeGatewayChatApprovalChoiceRefuse, nil, ""); r.Error != nil {
		t.Fatalf("refuse from the phone answered %q", *r.Error)
	}
	if got := fake.heard(t, w); got.allowed || got.cancelled {
		t.Fatalf("after refuse from the phone the agent heard %+v, want its call refused", got)
	}
}

func TestThePushForACallWithNoCommandShowsItsSummaryAndOffersNoLastingChoice(t *testing.T) {
	fake := approvalFakeOf(fakeagent.Codex)
	w, app, _, pushed := phonePushWorldRunning(t, true, true, pairHybrid, fake.harness)
	session, screen := approvingChat(t, w, app, fake)

	request := uuid.NewString()
	requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "ask other Open the pod bay doors"}))
	call := screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "call" && r.Summary == "Open the pod bay doors" && r.Approval != nil && r.Approval.State == "waiting"
	})
	note := pushed.nextApprovalPush(session)
	requireApprovalPush(t, note, call)
	if len(note.Approval.Patterns) != 0 {
		t.Fatalf("the push for a call of kind other offers patterns %q, want none", note.Approval.Patterns)
	}
}
