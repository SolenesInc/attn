package daemon_test

import (
	"encoding/json"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func (p *testPhone) watchCourier(session, id string, resume *int) {
	p.t.Helper()
	p.send(homegateway.HomeGatewayChatWatch{Cmd: "chat_watch", SessionID: session, Courier: id, Resume: resume})
}

func (p *testPhone) awaitCourier(id string) protocol.CourierFrame {
	p.t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		select {
		case frame := <-p.couriers:
			if frame.Courier == id {
				return frame
			}
		case <-guard.C:
			p.t.Fatalf("the home sent the phone nothing on courier %s for fakeagent.HangGuard=%s", id, fakeagent.HangGuard)
		}
	}
}

func (p *testPhone) ackCourier(id string, applied int) {
	p.t.Helper()
	p.send(homegateway.HomeGatewayCourierAck{Cmd: "courier_ack", Courier: id, Applied: applied})
}

func (p *testPhone) courierEnded(id string) homegateway.HomeGatewayCourierEnded {
	p.t.Helper()
	for {
		var ended homegateway.HomeGatewayCourierEnded
		p.next("courier_ended", &ended)
		if ended.Courier == id {
			return ended
		}
	}
}

func (p *testPhone) readChat(command homegateway.HomeGatewayChatRows) chatRowsPage {
	p.t.Helper()
	command.Cmd, command.RequestID = "chat_rows", uuid.NewString()
	var page chatRowsPage
	p.readPage(command, command.RequestID, &page)
	return page
}

// readPage sends a read of a chat and decodes the page that answers it.
func (p *testPhone) readPage(command any, request string, page any) {
	p.t.Helper()
	p.send(command)
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		select {
		case frame := <-p.chatPages:
			if frame.RequestID != request {
				continue
			}
			raw, err := courier.Inflate(frame.Page)
			if err != nil {
				p.t.Fatalf("a page of %d bytes does not inflate: %v", len(frame.Page), err)
			}
			if err := json.Unmarshal(raw, page); err != nil {
				p.t.Fatalf("the page of %T: %v: %s", command, err, raw)
			}
			return
		case <-guard.C:
			p.t.Fatalf("the home answered %+v with no page for fakeagent.HangGuard=%s", command, fakeagent.HangGuard)
		}
	}
}

func (p *testPhone) chatRowsFailure(command homegateway.HomeGatewayChatRows) string {
	p.t.Helper()
	command.Cmd = "chat_rows"
	p.send(command)
	var failed homegateway.HomeGatewayChatRowsResult
	p.next("chat_rows_result", &failed)
	if failed.RequestID != command.RequestID {
		p.t.Fatalf("chat_rows_result answers %q, want %q", failed.RequestID, command.RequestID)
	}
	return failed.Error
}

func (p *testPhone) talk(command any, request string) homegateway.HomeGatewayChatResult {
	p.t.Helper()
	var result homegateway.HomeGatewayChatResult
	if err := json.Unmarshal(p.request(command, request), &result); err != nil || result.Event != "chat_result" {
		p.t.Fatalf("the home answered %+v with %+v (%v), want a chat_result", command, result, err)
	}
	return result
}

func (p *testPhone) stopChat(session, request string, target *protocol.ChatStopTarget) homegateway.HomeGatewayChatResult {
	p.t.Helper()
	return p.talk(homegateway.HomeGatewayChatStop{Cmd: "chat_stop", RequestID: request, SessionID: session, Target: homegateway.HomeGatewayChatStopTarget{Conversation: target.Conversation, Entry: target.Entry}}, request)
}

func (p *testPhone) continueChat(session, request string) homegateway.HomeGatewayChatResult {
	p.t.Helper()
	return p.talk(homegateway.HomeGatewayChatContinue{Cmd: "chat_continue", RequestID: request, SessionID: session}, request)
}

func (p *testPhone) approvalRules() []homegateway.HomeGatewayApprovalRule {
	p.t.Helper()
	request := uuid.NewString()
	listed := p.talk(homegateway.HomeGatewayApprovalRules{Cmd: "approval_rules", RequestID: request}, request)
	requirePhoneTalked(p.t, "approval_rules", listed)
	return listed.Rules
}

func (p *testPhone) revokeRule(id string) homegateway.HomeGatewayChatResult {
	p.t.Helper()
	request := uuid.NewString()
	return p.talk(homegateway.HomeGatewayApprovalRuleRevoke{Cmd: "approval_rule_revoke", RequestID: request, ID: id}, request)
}

func (p *testPhone) submitToChat(session, request, words string) homegateway.SubmitResult {
	p.t.Helper()
	return p.submit(homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: request, SessionID: session, Text: words})
}

func (p *testPhone) submitAfterTurn(session, request, words string) homegateway.SubmitResult {
	p.t.Helper()
	return p.submit(homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: request, SessionID: session, Text: words, AfterTurn: protocol.Ptr(true)})
}

func (p *testPhone) submit(command homegateway.SubmitPrompt) homegateway.SubmitResult {
	p.t.Helper()
	var result homegateway.SubmitResult
	if err := json.Unmarshal(p.request(command, command.RequestID), &result); err != nil {
		p.t.Fatal(err)
	}
	return result
}

func requireSubmitted(t *testing.T, what string, r homegateway.SubmitResult) {
	t.Helper()
	if !r.Delivered {
		t.Fatalf("%s from the phone: %s", what, protocol.Deref(r.Message))
	}
}

func (p *testPhone) answerCall(session, call string, choice homegateway.HomeGatewayChatApprovalChoice, patterns []string) homegateway.HomeGatewayChatApproveResult {
	p.t.Helper()
	request := uuid.NewString()
	var result homegateway.HomeGatewayChatApproveResult
	if err := json.Unmarshal(p.request(homegateway.HomeGatewayChatApprove{Cmd: "chat_approve", RequestID: request, SessionID: session, Call: call, Choice: choice, Patterns: patterns}, request), &result); err != nil {
		p.t.Fatal(err)
	}
	return result
}

func requirePhoneTalked(t *testing.T, what string, r homegateway.HomeGatewayChatResult) {
	t.Helper()
	if r.Error != nil {
		t.Fatalf("%s from the phone: %s", what, *r.Error)
	}
}

// heldTurnRows are the boundaries after answered runs that the screen holds, which it leaves out of its drawn rows.
func (s *chatScreen) heldTurnRows() []chatRow {
	s.t.Helper()
	raw, err := json.Marshal(s.held["rows"])
	if err != nil {
		s.t.Fatal(err)
	}
	var rows []chatRow
	if err := json.Unmarshal(raw, &rows); err != nil {
		s.t.Fatal(err)
	}
	return turnRowsAmong(rows)
}

func turnRowsAmong(rows []chatRow) []chatRow {
	return slices.DeleteFunc(slices.Clone(rows), func(r chatRow) bool { return r.Tag != "turn" })
}

func phoneWorld(t *testing.T, agents ...fakeagent.Harness) (*world, *testworld.Peer) {
	t.Helper()
	w := newWorld(t, agents...)
	app := w.App()
	setSetting(t, app, "phone_access_enabled", "true")
	return w, app
}

func TestAPhoneFollowsAChatAndAnswersItsCallsAndItsStopForARunThatEndedSparesTheNext(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w, app := phoneWorld(t, fake.harness)
			session, desktop := approvingChat(t, w, app, fake)
			phone, sessions := welcomedPhone(t, w, app.SelectedProfile())
			if i := slices.IndexFunc(sessions, func(s homegateway.HomeGatewaySession) bool { return s.ID == session }); i < 0 || protocol.Deref(sessions[i].Kind) != homegateway.HomeGatewaySessionKindChat {
				t.Fatalf("the phone's sessions are %+v, want %s among them as a chat", sessions, session)
			} else {
				testworld.Await(app, protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
					return slices.ContainsFunc(m.Harnesses, func(h protocol.Harness) bool {
						return string(h.ID) == sessions[i].Agent && h.Name != "" && h.Name == protocol.Deref(sessions[i].AgentName)
					})
				})
			}
			screen := watchChatOver(t, phone, session, "phone-1", nil)
			if first := screen.next(); first.N != 1 || !first.Fresh {
				t.Fatalf("the phone's first message was n %d fresh %v, want a fresh n 1", first.N, first.Fresh)
			}

			first := awaitHeld(t, w, app, fake, screen, session, "rm -rf build")
			ended := screen.state().StopTarget
			if waiting := phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session, Waiting: protocol.Ptr(true)}).Rows; len(waiting) != 1 || waiting[0].ID != first.ID {
				t.Fatalf("the calls that wait are %+v, want %s alone", waiting, first.ID)
			}
			if r := phone.answerCall(session, first.ID, homegateway.HomeGatewayChatApprovalChoiceNow, nil); r.Error != nil {
				t.Fatalf("now from the phone: %s", *r.Error)
			}
			requireHeardAllowed(t, w, fake, "now from the phone")
			screen.awaitState(statusIs(protocol.ChatStatusIdle))

			held := awaitHeld(t, w, app, fake, screen, session, "git push origin main")
			const words = "then read the docs"
			requireTalked(t, "words that wait for the run's end", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: words, AfterTurn: protocol.Ptr(true)}))
			screen.awaitState(func(s protocol.ChatState) bool { return len(s.Inbox) == 1 })
			if r := phone.stopChat(session, "late-stop", ended); r.Error == nil {
				t.Fatal("a stop from the phone for the run that ended was taken, want it refused")
			}
			if r := phone.talk(json.RawMessage(`{"cmd":"chat_stop","request_id":"bare-stop","session_id":"`+session+`"}`), "bare-stop"); r.Error == nil {
				t.Fatal("a stop from the phone that names no run was taken, want it refused")
			}
			always := shownChoices(held)[protocol.Deref(held.Approval.Pick)]
			if r := phone.answerCall(session, held.ID, homegateway.HomeGatewayChatApprovalChoiceAlways, always); r.Error != nil {
				t.Fatalf("always from the phone: %s", *r.Error)
			}
			requireHeardAllowed(t, w, fake, "after a late stop, always from the phone")
			fake.takesWords(t, w, words)
			if answered := screen.awaitRow(func(r chatRow) bool { return r.Tag == "user" && r.Text == words }); answered.Entry <= held.Entry {
				t.Fatalf("the waiting words went to the chat at entry %d, want them after the second run's call at %d", answered.Entry, held.Entry)
			}
			if slices.ContainsFunc(screen.rows, func(r chatRow) bool { return r.Event == "interrupted" }) {
				t.Fatalf("the chat shows %q, want no interruption", rowTexts(screen.rows))
			}
			desktop.awaitRow(func(r chatRow) bool { return r.Tag == "user" && r.Text == words })

			rules := phone.approvalRules()
			if kept := approvalRules(t, app); len(rules) != 1 || len(kept) != 1 || rules[0].ID != kept[0].ID || rules[0].Pattern != always[0] || rules[0].Scope != homegateway.HomeGatewayApprovalRuleScopeAlways || rules[0].MadeIn != session || rules[0].MadeAt.IsZero() {
				t.Fatalf("the phone lists rules %+v, want the one always rule the desktop lists, %+v", rules, kept)
			}
			requirePhoneTalked(t, "a revoke", phone.revokeRule(rules[0].ID))
			if left := phone.approvalRules(); len(left) != 0 {
				t.Fatalf("after its revoke the phone lists rules %+v, want none", left)
			}
			if r := phone.revokeRule(rules[0].ID); r.Error == nil {
				t.Fatal("revoking a rule that is gone was taken, want it refused")
			}
		})
	}
}

func TestAPhonesAnswersReachOnlyTheCallsTheyNameAndLeaveTheChatsModeAlone(t *testing.T) {
	w, app := phoneWorld(t, fakeagent.Codex)
	fake := approvalFakeOf(fakeagent.Codex)
	session, _ := approvingChat(t, w, app, fake)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	screen := watchChatOver(t, phone, session, "phone-1", nil)
	waiting := func() []string {
		return rowIDs(phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session, Waiting: protocol.Ptr(true)}).Rows)
	}
	request := uuid.NewString()
	requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "asks touch a; touch b; touch c"}))
	w.AwaitACPRead(acpPrompt)
	var held []chatRow
	for _, command := range []string{"touch a", "touch b", "touch c"} {
		held = append(held, screen.awaitRow(func(r chatRow) bool {
			return r.Subject == command && r.Approval != nil && r.Approval.State == "waiting"
		}))
	}
	if got := waiting(); !slices.Equal(got, rowIDs(held)) {
		t.Fatalf("the calls that wait are %q, want %q", got, rowIDs(held))
	}
	requireTalked(t, "now from the desktop", approveLasting(app, session, held[0].ID, "now"))
	requireHeardAllowed(t, w, fake, "now from the desktop")
	if r := phone.answerCall(session, held[0].ID, homegateway.HomeGatewayChatApprovalChoiceRefuse, nil); r.Error == nil {
		t.Fatal("the phone refused a call the desktop had allowed, want its answer refused")
	}
	if got := waiting(); !slices.Equal(got, rowIDs(held[1:])) {
		t.Fatalf("after the desktop's answer and the phone's late one, %q wait, want %q", got, rowIDs(held[1:]))
	}

	exact := []string{"touch b"}
	requireOffered(t, held[1], exact...)
	if picked := shownChoices(held[1])[protocol.Deref(held[1].Approval.Pick)]; slices.Equal(picked, exact) {
		t.Fatalf("the card starts at %q, want the phone to change the pattern", picked)
	}
	if r := phone.answerCall(session, held[1].ID, homegateway.HomeGatewayChatApprovalChoiceSession, exact); r.Error != nil {
		t.Fatalf("this session from the phone: %s", *r.Error)
	}
	requireHeardAllowed(t, w, fake, "this session from the phone")
	if got := waiting(); !slices.Equal(got, rowIDs(held[2:])) {
		t.Fatalf("after this session on %q, %q wait, want %q", held[1].Subject, got, rowIDs(held[2:]))
	}
	rules := phone.approvalRules()
	if len(rules) != 1 || rules[0].Pattern != "touch b" || rules[0].Scope != homegateway.HomeGatewayApprovalRuleScopeSession {
		t.Fatalf("the phone lists rules %+v, want its one touch b rule for this session", rules)
	}
	watchChat(t, app, session, "desktop-after", nil).awaitPermission(protocol.ChatPermissionModeAcceptEdits, everyPermissionMode...)
}

func TestAPhonesWordsJoinTheRunOrWaitForItsEndAndReachTheChatOnceWhenTheirReplyIsLost(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w, app := phoneWorld(t, fake.harness)
			session := fake.idle(t, w, app)
			phone, _ := welcomedPhone(t, w, app.SelectedProfile())
			screen := watchChatOver(t, phone, session, "phone-1", nil)

			held, release := fake.held(t)
			phone.send(homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: "words-1", SessionID: session, Text: held})
			if got := fake.prompted(t, w, session); got != held {
				t.Fatalf("the chat got %q, want the phone's words", got)
			}
			phone.leave()
			phone = phone.back()
			screen = screen.resumeOver(phone, session)
			requireSubmitted(t, "the words whose reply was lost, sent again", phone.submitToChat(session, "words-1", held))
			if got := fake.taken(w, session); got != 1 {
				t.Fatalf("words sent twice under one request reached the chat %d times, want once", got)
			}

			const waits, joins = "then update the docs", "only the payment step"
			requireSubmitted(t, "words for after the turn", phone.submitAfterTurn(session, "words-2", waits))
			requireSubmitted(t, "words for after the turn, sent again", phone.submitAfterTurn(session, "words-2", waits))
			inbox := screen.awaitState(func(s protocol.ChatState) bool {
				return slices.ContainsFunc(s.Inbox, func(in protocol.ChatQueuedInput) bool { return in.Text == waits })
			}).Inbox
			if len(inbox) != 1 || inbox[0].Steer {
				t.Fatalf("the chat's waiting messages are %+v, want %q once, waiting for the turn's end", inbox, waits)
			}
			requireSubmitted(t, "words for the running turn", phone.submitToChat(session, "words-3", joins))
			fake.steered(t, w, session, joins, release)
			fake.queued(t, w, session, waits)
			screen.awaitState(statusIs(protocol.ChatStatusIdle))

			var said []string
			for _, row := range idleRows(t, app, session, 0) {
				if row.Tag == "user" {
					said = append(said, row.Text)
				}
			}
			if want := []string{held, joins, waits}; !slices.Equal(said, want) {
				t.Fatalf("the chat shows the phone's words as %q, want %q", said, want)
			}
		})
	}
}

func TestAPhoneGoesBackOnceWhenItsReplyIsLostAndReadsAndBringsBackTheTurnsThatLeft(t *testing.T) {
	w, app := phoneWorld(t, fakeagent.Claude)
	g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
	session := string(g.session)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	live := func() []chatRow {
		return drawnRows(phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session}).Rows)
	}

	back := homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: "back-1", SessionID: session, Text: "another way", BackTo: protocol.Ptr(int(g.find("second").Entry))}
	mark := len(app.Log())
	phone.send(back)
	task := w.HeadlessTask()
	requireRemembers(t, "after a phone took the chat back", task, "user: first", "assistant: one")
	phone.leave()
	phone = phone.back()
	requireSubmitted(t, "the go-back whose reply was lost, sent again", phone.submit(back))
	task.Answer("three")
	turnEnded(app, session, mark)
	rows := live()
	requireRows(t, "after a phone sent one go-back twice", rows, "user: first | assistant: one | went_back: 1 | user: another way | assistant: three")

	went := int(wentBack(t, rows).Entry)
	aside := drawnRows(phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session, From: protocol.Ptr(1), Aside: &went}).Rows)
	requireRows(t, "among the turns that left, on the phone,", aside, "user: second | assistant: two")

	phone.send(homegateway.HomeGatewayChatNote{Cmd: "chat_note", RequestID: "note-1", SessionID: session, BackTo: int(g.find("another way").Entry)})
	g.questioned().Answer("Another way was tried.")
	var r homegateway.HomeGatewayChatResult
	if phone.next("chat_result", &r); r.RequestID != "note-1" || r.Error != nil || protocol.Deref(r.Note) != "Another way was tried." {
		t.Fatalf("the summary reached the phone as %+v", r)
	}

	bring := homegateway.HomeGatewayChatBringBack{Cmd: "chat_bring_back", RequestID: "bring-1", SessionID: session, GoBack: went}
	screen := watchChat(t, app, session, "screen-1", nil)
	requirePhoneTalked(t, "bringing the turns back", phone.talk(bring, bring.RequestID))
	screen.awaitRow(func(r chatRow) bool { return r.RequestID == bring.RequestID })
	requirePhoneTalked(t, "bringing the turns back, sent again", phone.talk(bring, bring.RequestID))
	requireRows(t, "after the phone brought the turns back", live(), "user: first | assistant: one | went_back: 1 | user: second | assistant: two")

	told := homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: "back-2", SessionID: session, Text: "a third way", BackTo: protocol.Ptr(int(g.find("second").Entry)), Note: protocol.Ptr("Two ways were tried.")}
	requireSubmitted(t, "a go-back with a summary", phone.submit(told))
	task = w.HeadlessTask()
	if !strings.Contains(task.Prompt, "Two ways were tried.") {
		t.Fatalf("after a phone went back with a summary Claude read %q", task.Prompt)
	}
	task.Answer("four")
}

func TestAPhoneTakesTheFilesBackWithTheTurnsThatLeave(t *testing.T) {
	w, app := phoneWorld(t, fakeagent.Claude)
	folder := newCheckoutFolder(t, w.Path("shop"))
	g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
	session := string(g.session)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	before := folder.files()
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	folder.write("a", "a, by the agent\n")
	folder.write("new", "new\n")
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())

	second := int(g.find("second").Entry)
	phone.send(homegateway.HomeGatewayChatPointFiles{Cmd: "chat_point_files", RequestID: "files-1", SessionID: session, BackTo: second})
	var r homegateway.HomeGatewayChatResult
	if phone.next("chat_result", &r); r.RequestID != "files-1" || r.Error != nil || r.Files == nil || *r.Files != (homegateway.HomeGatewayPointFiles{Changes: 2, Added: 1, Removed: 2}) {
		t.Fatalf("what going back would do to the files reached the phone as %+v, files %+v", r, r.Files)
	}

	requireSubmitted(t, "a go-back with the files", phone.submit(homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: "back-1", SessionID: session, Text: "another way", BackTo: &second, RestoreFiles: protocol.Ptr(true)}))
	w.HeadlessTask().Answer("three")
	folder.requireFiles("after a phone took the files back", before)
}

func TestAPhonesLoneCompactWaitsForTheRunCompactsOnceAndStopsWhenThePhoneCancelsIt(t *testing.T) {
	w, app := phoneWorld(t, fakeagent.OpenCode)
	fake := acpChatFake(fakeagent.OpenCode)
	session := fake.idle(t, w, app)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	screen := watchChatOver(t, phone, session, "phone-1", nil)
	held, release := fake.held(t)
	requireSubmitted(t, "the first words", phone.submitToChat(session, "words-1", held))
	fake.prompted(t, w, session)

	finish := w.HoldACPCompact()
	defer finish()
	for _, what := range []string{"/compact while the chat works", "the same /compact again"} {
		requireSubmitted(t, what, phone.submitToChat(session, "compact-1", " /compact "))
	}
	release()
	if got := w.AwaitACPRead(acpPrompt).Blocks; !slices.Equal(got, []string{"/compact"}) {
		t.Fatalf("after its run the agent read %q, want a lone /compact", got)
	}
	compacting := screen.awaitState(statusIs(protocol.ChatStatusCompacting))
	if got := fake.taken(w, session); got != 2 {
		t.Fatalf("the agent took %d prompts, want the first words and one /compact", got)
	}
	requirePhoneTalked(t, "stop", phone.stopChat(session, "stop-1", compacting.StopTarget))
	w.AwaitACPRead(acpCancel)
	requireNoCompactUserRow(t, readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows)
}

func TestAPhoneStopsTheRunItSeesAndContinuesItUntilTheChatCloses(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w, app := phoneWorld(t, fake.harness)
			session := fake.idle(t, w, app)
			phone, _ := welcomedPhone(t, w, app.SelectedProfile())
			screen := watchChatOver(t, phone, session, "phone-1", nil)
			held, _ := fake.held(t)
			if r := phone.submitToChat(session, "words-1", held); !r.Delivered {
				t.Fatalf("words from the phone to an idle chat: %s", protocol.Deref(r.Message))
			}
			fake.prompted(t, w, session)
			running := screen.awaitState(func(s protocol.ChatState) bool { return s.StopTarget != nil })
			waiting := []string{"then update the docs", "and the changelog"}
			for i, words := range waiting {
				requireSubmitted(t, "words for after the turn", phone.submitAfterTurn(session, "waits-"+strconv.Itoa(i), words))
			}

			requirePhoneTalked(t, "stop", phone.stopChat(session, "stop-1", running.StopTarget))
			fake.stopped(t, w, session)
			if request, withdrawn := stopOf(t, screen.awaitRow(func(r chatRow) bool { return r.Kind == "interrupted" || r.Event == "interrupted" })); request != "stop-1" || !slices.Equal(withdrawn, waiting) {
				t.Fatalf("the chat's stop row names request %q and gives back %q, want the phone's stop-1 and %q", request, withdrawn, waiting)
			}
			screen.awaitState(statusIs(protocol.ChatStatusIdle))

			requirePhoneTalked(t, "continue", phone.continueChat(session, "continue-1"))
			fake.continued(t, w, session)
			if r := phone.continueChat(session, "continue-2"); r.Error == nil {
				t.Fatal("continuing a chat that was just continued was taken, want it refused")
			}

			app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session)})
			if ended := phone.courierEnded("phone-1"); ended.Outpost != nil || ended.Reason == "" {
				t.Fatalf("closing the chat ended the phone's courier with %+v, want a reason and no outpost", ended)
			}
		})
	}
}

func TestAPhonesPagesHoldTheSameRowsAndTurnBoundariesAsItsLiveTimeline(t *testing.T) {
	w, app := phoneWorld(t, fakeagent.Codex)
	session := idleChat(t, w, app)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	screen := watchChatOver(t, phone, session, "phone-1", nil)
	words := []string{"call 2", testworld.Incompressible(1, 200_000), "call 3"}
	for i, text := range words {
		chatTurn(t, app, session, "words-"+strconv.Itoa(i), text)
	}
	for len(screen.heldTurnRows()) < len(words) {
		screen.ack(screen.next().N)
	}
	live := screen.heldTurnRows()

	var paged, footers []chatRow
	pages := 0
	query := homegateway.HomeGatewayChatRows{SessionID: session, Limit: protocol.Ptr(1)}
	for {
		page := phone.readChat(query)
		pages++
		paged, footers = slices.Concat(drawnRows(slices.Clone(page.Rows)), paged), slices.Concat(turnRowsAmong(page.Rows), footers)
		if page.Before == 0 {
			break
		}
		query.To = protocol.Ptr(int(page.Before))
	}
	if pages < len(words) || !slices.Equal(rowIDs(paged), rowIDs(screen.rows)) {
		t.Fatalf("%d pages read %v, want at least one a run and the rows of the live timeline, %v", pages, rowIDs(paged), rowIDs(screen.rows))
	}
	requireSameTurns(t, "the pages", footers, live)

	last := live[len(live)-1]
	from, to := int(last.Entry)-1, int(last.Entry)
	split := phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session, From: &from, To: &to})
	requireSameTurns(t, "a range that starts inside the last run", turnRowsAmong(split.Rows), live[len(live)-1:])

	folded := screen.rows[slices.IndexFunc(screen.rows, func(r chatRow) bool { return r.Tag == "work" })]
	from, to = int(folded.From), int(folded.To)
	calls := phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session, From: &from, To: &to, Work: &folded.ID})
	if len(calls.Rows) != 2 || slices.ContainsFunc(calls.Rows, func(r chatRow) bool { return r.Tag != "call" }) {
		t.Fatalf("work row %s read %q, want the 2 calls it stands for", folded.ID, rowTexts(calls.Rows))
	}
}

func requireSameTurns(t *testing.T, what string, got, want []chatRow) {
	t.Helper()
	same := func(a, b chatRow) bool {
		return a.ID == b.ID && a.Entry == b.Entry && a.At == b.At && a.Ms == b.Ms && a.At != 0
	}
	if !slices.EqualFunc(got, want, same) {
		t.Fatalf("%s hold turn rows %+v, want the live timeline's %+v", what, got, want)
	}
}

func TestAPhoneOfAnotherProfileCanNeitherReadNorDriveAChat(t *testing.T) {
	fake := approvalFakeOf(fakeagent.Codex)
	w, app := phoneWorld(t, fake.harness)
	session, desktop := approvingChat(t, w, app, fake)
	call := awaitHeld(t, w, app, fake, desktop, session, "git push origin main")
	requireTalked(t, "always", approveLasting(app, session, call.ID, "always", shownChoices(call)[0]...))
	requireHeardAllowed(t, w, fake, "always")
	desktop.awaitState(statusIs(protocol.ChatStatusIdle))
	rule := approvalRules(t, app)[0]
	held := awaitHeld(t, w, app, fake, desktop, session, "rm -rf build")
	own, _ := welcomedPhone(t, w, app.SelectedProfile())
	screen := watchChatOver(t, own, session, "phone-1", nil)
	screen.next()

	elsewhere, sessions := welcomedPhone(t, w, createProfile(app, "Elsewhere").ID)
	if len(sessions) != 0 {
		t.Fatalf("a phone of another profile sees sessions %+v, want none", sessions)
	}
	elsewhere.watchCourier(session, "phone-1", nil)
	if ended := elsewhere.courierEnded("phone-1"); ended.Reason == "" {
		t.Fatal("a watch from another profile ended with no reason")
	}
	elsewhere.ackCourier("phone-1", screen.n)
	elsewhere.send(homegateway.HomeGatewayCourierClose{Cmd: "courier_close", Courier: "phone-1"})
	if why := elsewhere.chatRowsFailure(homegateway.HomeGatewayChatRows{SessionID: session, RequestID: "rows"}); why == "" {
		t.Fatal("a chat_rows from another profile failed with no reason")
	}
	if r := elsewhere.submitToChat(session, "words", "run it"); r.Delivered {
		t.Error("words from another profile reached the chat")
	}
	if r := elsewhere.answerCall(session, held.ID, homegateway.HomeGatewayChatApprovalChoiceNow, nil); r.Error == nil {
		t.Error("a phone of another profile answered the chat's call")
	}
	if r := elsewhere.stopChat(session, "stop", screen.state().StopTarget); r.Error == nil {
		t.Error("a phone of another profile stopped the chat")
	}
	if r := elsewhere.continueChat(session, "continue"); r.Error == nil {
		t.Error("a phone of another profile continued the chat")
	}
	if rules := elsewhere.approvalRules(); len(rules) != 0 {
		t.Errorf("a phone of another profile lists rules %+v, want none", rules)
	}
	if r := elsewhere.revokeRule(rule.ID); r.Error == nil {
		t.Error("a phone of another profile revoked the rule")
	}

	if rules := approvalRules(t, app); len(rules) != 1 || rules[0] != rule {
		t.Errorf("the profile keeps rules %+v, want its one rule %+v", rules, rule)
	}
	requireTalked(t, "now", approve(t, app, session, held.ID, "approve-1", "now", ""))
	requireHeardAllowed(t, w, fake, "after all another profile's phone sent")
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	if len(elsewhere.couriers) != 0 || len(elsewhere.chatPages) != 0 {
		t.Errorf("a phone of another profile got %d courier frames and %d pages, want none", len(elsewhere.couriers), len(elsewhere.chatPages))
	}
}

func TestAWatchStillOpeningHoldsUpNoTerminalInputAndResumesOnThePhonesNextConnection(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	carried := w.PauseAt(pausepoint.ChatWatchCarried)
	disconnected := w.PassesOf(pausepoint.PtySizesReleased)
	app := w.App()
	setSetting(t, app, "phone_access_enabled", "true")
	session := idleChat(t, w, app)
	shell := w.Spawn(app, shellHarness, w.Path("shell"))
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())

	screen := watchChatOver(t, phone, session, "phone-1", nil)
	carried.Await()
	screen.next()
	terminal := phone.attach(app.Terminal(shell), 80, 24, phoneCredit)
	phone.send(homegateway.TerminalInput{Cmd: "terminal_input", TerminalID: terminal.id, Data: "echo beside-$((20+22))\n"})
	for !strings.Contains(string(terminal.shown), "beside-42") {
		terminal.read()
	}

	phone.leave()
	<-disconnected
	carried.Release()
	w.awaitTimer(courier.GraceTimer)
	chatTurn(t, app, session, "words-1", "while the phone was away")
	back := screen.resumeOver(phone.back(), session)
	if gap := back.next(); gap.N != screen.n+1 || gap.Fresh {
		t.Fatalf("the phone came back to n %d fresh %v, want the gap as n %d", gap.N, gap.Fresh, screen.n+1)
	}
	back.awaitRow(func(r chatRow) bool { return strings.Contains(r.Text, "while the phone was away") })
}

// stallWithPagesInFlight stops the home's uplink to the Cloud Relay while the phone reads pages of a long chat, and
// returns once more of them wait than the home holds for a phone, so a write to the uplink is stuck.
func stallWithPagesInFlight(t *testing.T, w *world, app *testworld.Peer, phone *testPhone, screen *chatScreen, session string, behind <-chan struct{}) (resume func()) {
	t.Helper()
	const wordBytes = 400_000
	chatTurn(t, app, session, "words-1", testworld.Incompressible(1, wordBytes))
	for len(screen.heldTurnRows()) == 0 {
		screen.ack(screen.next().N)
	}
	resume = w.cloud.Stall()
	// Each page holds the words and their echo, about 600 KB deflated: 60 are past the 8 MiB a home holds for a phone
	// and what the kernel buffers between the two.
	const pages = 60
	for i := range pages {
		phone.send(homegateway.HomeGatewayChatRows{Cmd: "chat_rows", SessionID: session, RequestID: "page-" + strconv.Itoa(i)})
	}
	<-behind
	return resume
}

func TestAPhoneThatStopsReadingLosesItsLinkWhileADesktopWatchOfTheSameChatRunsOn(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	behind := w.PassesOf(pausepoint.HomeGatewayPhoneBehind)
	app := w.App()
	setSetting(t, app, "phone_access_enabled", "true")
	session := idleChat(t, w, app)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	desktop := watchChat(t, app, session, "desktop-1", nil)
	screen := watchChatOver(t, phone, session, "phone-1", nil)
	resume := stallWithPagesInFlight(t, w, app, phone, screen, session, behind)
	defer resume()
	chatTurn(t, app, session, "words-2", "while the phone reads nothing")
	desktop.awaitRow(func(r chatRow) bool { return strings.Contains(r.Text, "you said: while the phone reads nothing") })

	resume()
	phone.awaitClosedBy(4000)
	back := screen.resumeOver(phone.back(), session)
	if gap := back.next(); gap.N != screen.n+1 || gap.Fresh {
		t.Fatalf("the phone came back to n %d fresh %v, want the gap as n %d", gap.N, gap.Fresh, screen.n+1)
	}
	back.awaitRow(func(r chatRow) bool { return strings.Contains(r.Text, "you said: while the phone reads nothing") })
}

func TestAHomeWhoseUplinkStallsInAPageDialsAgainAndThePhoneResumesItsChat(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	behind := w.PassesOf(pausepoint.HomeGatewayPhoneBehind)
	app := w.App()
	setSetting(t, app, "phone_access_enabled", "true")
	session := idleChat(t, w, app)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	screen := watchChatOver(t, phone, session, "phone-1", nil)
	resume := stallWithPagesInFlight(t, w, app, phone, screen, session, behind)
	defer resume()

	mark := app.EventCount()
	stopPings := w.stack.FireTimers(cloudlink.PingTimer)
	testworld.AwaitSince(app, mark, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnecting && protocol.Deref(m.Link.Error) == "the Cloud Relay did not answer a ping within 15s"
	})
	stopPings()
	mark = app.EventCount()
	resume()
	testworld.AwaitSince(app, mark, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})

	phone.leave()
	chatTurn(t, app, session, "words-2", "while the phone was away")
	back := screen.resumeOver(phone.back(), session)
	if gap := back.next(); gap.N != screen.n+1 || gap.Fresh {
		t.Fatalf("the phone came back to n %d fresh %v, want the gap as n %d", gap.N, gap.Fresh, screen.n+1)
	}
	back.awaitRow(func(r chatRow) bool { return strings.Contains(r.Text, "you said: while the phone was away") })
}

func TestALongMessageCrossesInPartsBothWaysAndOneLostHalfwayLeavesNothingBehind(t *testing.T) {
	fake := approvalFakeOf(fakeagent.Codex)
	w, app := phoneWorld(t, fake.harness)
	session, screen := approvingChat(t, w, app, fake)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	submit := func(request, words string) homegateway.SubmitPrompt {
		return homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: request, SessionID: session, Text: words}
	}
	taken := func(what, words string) {
		t.Helper()
		if got := w.AwaitACPRead(acpPrompt).Text; got != words {
			t.Fatalf("%s: the agent took %d bytes, want the %d the phone sent, unchanged", what, len(got), len(words))
		}
	}

	phone.socket.SendAllButTheLastPart(submit("lost", testworld.Incompressible(1, 150_000)))
	phone.leave()
	phone = phone.back()

	envelope := len(testworld.PhoneFrame(t, submit("size-0", "")))
	for i, frame := range []int{cloudlink.MaxMessageBytes, cloudlink.MaxMessageBytes + 1, 2*(cloudlink.MaxMessageBytes-2) + 1} {
		mark := len(app.Log())
		words := testworld.Incompressible(uint64(i), frame)[:frame-envelope]
		if r := phone.submitToChat(session, "size-"+strconv.Itoa(i), words); !r.Delivered {
			t.Fatalf("a command of %d bytes: %s", frame, protocol.Deref(r.Message))
		}
		taken("a command of "+strconv.Itoa(frame)+" bytes", words)
		turnEnded(app, session, mark)
		rows := phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session, Limit: protocol.Ptr(1)}).Rows
		if !slices.ContainsFunc(rows, func(r chatRow) bool { return r.Tag == "user" && r.Text == words }) {
			t.Fatalf("the page after a command of %d bytes does not hold its words", frame)
		}
	}

	mark := len(app.Log())
	words := testworld.Incompressible(9, 150_000)
	finish := phone.socket.SendAllButTheLastPart(submit("held", words))
	phone.send(homegateway.HomeGatewayPing{Cmd: "ping"})
	var pong homegateway.HomeGatewayPong
	phone.next("pong", &pong)
	finish()
	taken("a message with a ping between its parts", words)
	turnEnded(app, session, mark)

	call := awaitHeld(t, w, app, fake, screen, session, "rm -rf build")
	why := testworld.Incompressible(10, 100_000)
	phone.send(homegateway.HomeGatewayChatApprove{Cmd: "chat_approve", RequestID: "refuse", SessionID: session, Call: call.ID, Choice: homegateway.HomeGatewayChatApprovalChoiceRefuse, Words: &why})
	var refused homegateway.HomeGatewayChatApproveResult
	phone.next("chat_approve_result", &refused)
	if refused.Error != nil {
		t.Fatalf("a refusal with %d bytes of words: %s", len(why), *refused.Error)
	}
	fake.heard(t, w)
	if got := w.AwaitACPRead(acpPrompt).Text; !strings.Contains(got, why) {
		t.Fatalf("the agent read %d bytes with the refusal, want the phone's %d among them", len(got), len(why))
	}

	phone.socket.Send(submit("too-long", strings.Repeat("x", protocol.MaxSocketFrameBytes)))
	phone.refusedWith("this phone sent a message larger than 8 MiB")
}

func TestAPhonesChatIDsAreRefusedWhenAFrameCannotCarryThem(t *testing.T) {
	w, app := phoneWorld(t, fakeagent.Codex)
	session := idleChat(t, w, app)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	tooLong := strings.Repeat("x", protocol.MaxFrameID+1)
	phone.watchCourier(session, tooLong, nil)
	if why := phone.courierEnded(tooLong).Reason; !strings.Contains(why, strconv.Itoa(protocol.MaxFrameID)) {
		t.Errorf("a courier id of %d bytes ended with %q, want it naming the limit", len(tooLong), why)
	}
	for _, id := range []string{tooLong, ""} {
		if why := phone.chatRowsFailure(homegateway.HomeGatewayChatRows{SessionID: session, RequestID: id}); !strings.Contains(why, "request") {
			t.Errorf("a chat_rows with a request id of %d bytes failed with %q, want it naming the id", len(id), why)
		}
	}
	if screen := watchChatOver(t, phone, session, tooLong[1:], nil); screen.next().N != 1 {
		t.Error("a courier id of the longest length did not open")
	}
}
