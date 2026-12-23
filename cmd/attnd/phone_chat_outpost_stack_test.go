package main_test

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

type chatPhone struct {
	t      *testing.T
	socket *testworld.PhoneSocket
	read   [][]byte
}

func pairChatPhone(t *testing.T, app *testworld.Peer, cloud *testworld.Cloud) *chatPhone {
	t.Helper()
	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)
	qr := testworld.ParsePhoneQR(t, beginPairing(t, app, app.SelectedProfile(), "pair").Qr)
	socket, err := testworld.NewPhone(t, cloud, "Test iPhone").DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()
	return &chatPhone{t: t, socket: socket}
}

// take consumes the first message the phone has read, or now reads, that match accepts.
func (p *chatPhone) take(what string, match func([]byte) bool) []byte {
	p.t.Helper()
	if i := slices.IndexFunc(p.read, match); i >= 0 {
		message := p.read[i]
		p.read = slices.Delete(p.read, i, i+1)
		return message
	}
	for {
		message, err := p.socket.Next()
		if err != nil {
			p.t.Fatalf("the phone awaits %s: %v", what, err)
		}
		if match(message) {
			return message
		}
		p.read = append(p.read, message)
	}
}

func (p *chatPhone) watchCourier(session, id string, resume *int) {
	p.socket.Send(homegateway.HomeGatewayChatWatch{Cmd: "chat_watch", SessionID: session, Courier: id, Resume: resume})
}

func (p *chatPhone) awaitCourier(id string) protocol.CourierFrame {
	p.t.Helper()
	var frame protocol.CourierFrame
	p.take("courier "+id, func(message []byte) bool {
		decoded, err := protocol.DecodeCourierFrame(message)
		frame = decoded
		return err == nil && decoded.Courier == id
	})
	return frame
}

func (p *chatPhone) ackCourier(id string, applied int) {
	p.socket.Send(homegateway.HomeGatewayCourierAck{Cmd: "courier_ack", Courier: id, Applied: applied})
}

// courierEnded awaits the end of courier id and drops what it sent that no screen applied, so a watch that resumes it
// reads only what the resumed courier sends.
func (p *chatPhone) courierEnded(id string) homegateway.HomeGatewayCourierEnded {
	p.t.Helper()
	var ended homegateway.HomeGatewayCourierEnded
	p.take("the end of courier "+id, func(message []byte) bool {
		return json.Unmarshal(message, &ended) == nil && ended.Event == "courier_ended" && ended.Courier == id
	})
	p.read = slices.DeleteFunc(p.read, func(message []byte) bool {
		frame, err := protocol.DecodeCourierFrame(message)
		return err == nil && frame.Courier == id
	})
	return ended
}

type phoneAnswer struct {
	Event     string                                `json:"event"`
	RequestID string                                `json:"request_id"`
	Error     *string                               `json:"error"`
	Message   *string                               `json:"message"`
	Delivered bool                                  `json:"delivered"`
	Rules     []homegateway.HomeGatewayApprovalRule `json:"rules"`
}

func (p *chatPhone) request(request string, command any) phoneAnswer {
	p.t.Helper()
	p.socket.Send(command)
	var answer phoneAnswer
	p.take("the answer to "+request, func(message []byte) bool {
		answer = phoneAnswer{}
		return json.Unmarshal(message, &answer) == nil && answer.RequestID == request
	})
	return answer
}

func (p *chatPhone) do(what, request string, command any) phoneAnswer {
	p.t.Helper()
	answer := p.request(request, command)
	if answer.Error != nil {
		p.t.Fatalf("%s from the phone on the outpost's chat: %s", what, *answer.Error)
	}
	return answer
}

func (p *chatPhone) say(session, request, words string) {
	p.t.Helper()
	if sent := p.do("words", request, homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: request, SessionID: session, Text: words}); !sent.Delivered {
		p.t.Fatalf("words from the phone to the outpost's chat: %s", protocol.Deref(sent.Message))
	}
}

func (p *chatPhone) picture(session, id string) []byte {
	p.t.Helper()
	request := uuid.NewString()
	p.socket.Send(homegateway.HomeGatewayChatPicture{Cmd: "chat_picture", RequestID: request, SessionID: session, PictureID: id})
	var chunk homegateway.HomeGatewayChatPictureChunk
	answer := p.take("the picture "+id, func(message []byte) bool {
		chunk = homegateway.HomeGatewayChatPictureChunk{}
		return json.Unmarshal(message, &chunk) == nil && chunk.RequestID == request
	})
	data, err := base64.StdEncoding.DecodeString(chunk.DataBase64)
	if err != nil || chunk.Event != "chat_picture_chunk" || len(data) != chunk.Size {
		p.t.Fatalf("the picture %s came as %.200s (%v), want it whole in one chunk", id, answer, err)
	}
	return data
}

func phoneStopTarget(screen *courierScreen) homegateway.HomeGatewayChatStopTarget {
	screen.t.Helper()
	target := screen.awaitState(func(s protocol.ChatState) bool { return s.StopTarget != nil }).StopTarget
	return homegateway.HomeGatewayChatStopTarget{Conversation: target.Conversation, Entry: target.Entry}
}

func (p *chatPhone) waiting(session, request string) []courierRow {
	p.t.Helper()
	p.socket.Send(homegateway.HomeGatewayChatRows{Cmd: "chat_rows", RequestID: request, SessionID: session, Waiting: protocol.Ptr(true)})
	var frame protocol.ChatRowsFrame
	p.take("the page of "+request, func(message []byte) bool {
		decoded, err := protocol.DecodeChatRowsFrame(message)
		frame = decoded
		return err == nil && decoded.RequestID == request
	})
	raw, err := courier.Inflate(frame.Page)
	if err != nil {
		p.t.Fatal(err)
	}
	var page struct {
		Rows []courierRow `json:"rows"`
	}
	if err := json.Unmarshal(raw, &page); err != nil {
		p.t.Fatalf("the page of the calls that wait: %v: %s", err, raw)
	}
	return page.Rows
}

func TestAPhoneReadsAndDrivesAChatOnAnOutpostAndALateStopSparesTheNextRun(t *testing.T) {
	t.Setenv("ATTN_TEST_CLOUD_URL", "")
	cloud := testworld.StartCloud(t)
	pair := acpChatOutpostPair(t, func(p *testworld.OutpostPair) { p.Home.Vars = append(p.Home.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL) })
	app := pair.App
	session := pair.Home.Spawn(app, fakeagent.Codex, pair.Outpost.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if r := testworld.Request(app, protocol.ChatPermissionModeMessage{Cmd: protocol.CmdChatPermissionMode, RequestID: "mode", SessionID: protocol.SessionID(session), Mode: protocol.ChatPermissionModeAcceptEdits},
		protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == "mode" }); !r.Success {
		t.Fatalf("switch the outpost's chat to accept edits: %s", protocol.Deref(r.Error))
	}
	phone := pairChatPhone(t, app, cloud)
	agentAllowed := func(what string) {
		t.Helper()
		if read := pair.Outpost.AwaitACPRead(fakeagent.ACPPermission).Text; !strings.Contains(read, `"once"`) {
			t.Fatalf("%s: the outpost's agent read %q, want its call allowed once", what, read)
		}
	}
	screen := watchCourierOver(t, phone, session, "phone-1", nil)
	if first := screen.next(); first.N != 1 || !first.Fresh {
		t.Fatalf("the phone's first message from the outpost was n %d fresh %v, want a fresh n 1", first.N, first.Fresh)
	}
	asked := func(calls int) courierRow {
		t.Helper()
		var call courierRow
		screen.awaitRows(func(rows []courierRow) bool {
			seen := slices.DeleteFunc(slices.Clone(rows), func(r courierRow) bool { return r.Tag != "call" || r.Approval == nil })
			if len(seen) < calls || seen[calls-1].Approval.State != "waiting" {
				return false
			}
			call = seen[calls-1]
			return true
		})
		return call
	}

	phone.say(session, "words-1", "ask rm -rf build")
	pair.Outpost.AwaitACPRead(acpPrompt)
	first := asked(1)
	ended := phoneStopTarget(screen)
	if rows := phone.waiting(session, "waiting-1"); len(rows) != 1 || rows[0].ID != first.ID {
		t.Fatalf("the calls that wait on the outpost are %+v, want %s alone", rows, first.ID)
	}
	mark := len(app.Log())
	phone.do("now", "now-1", homegateway.HomeGatewayChatApprove{Cmd: "chat_approve", RequestID: "now-1", SessionID: session, Call: first.ID, Choice: homegateway.HomeGatewayChatApprovalChoiceNow})
	agentAllowed("now from the phone")
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	t.Log("(1) the phone followed the outpost's chat, read the call that waited and allowed it")

	phone.say(session, "words-2", "ask git push origin main")
	pair.Outpost.AwaitACPRead(acpPrompt)
	held := asked(2)
	const queued = "then read the docs"
	if r := testworld.Request(app, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-3", SessionID: protocol.SessionID(session), Text: queued, AfterTurn: protocol.Ptr(true)},
		protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == "words-3" }); !r.Success {
		t.Fatalf("words that wait for the run's end on the outpost: %s", protocol.Deref(r.Error))
	}
	refused := phone.request("late-stop", homegateway.HomeGatewayChatStop{Cmd: "chat_stop", RequestID: "late-stop", SessionID: session, Target: ended})
	if refused.Error == nil {
		t.Fatal("the outpost took a stop for the run that ended, want it refused")
	}
	phone.do("always", "always-1", homegateway.HomeGatewayChatApprove{Cmd: "chat_approve", RequestID: "always-1", SessionID: session, Call: held.ID, Choice: homegateway.HomeGatewayChatApprovalChoiceAlways, Patterns: []string{"git push *"}})
	agentAllowed("after a late stop, always from the phone")
	if got := pair.Outpost.AwaitACPRead(acpPrompt).Text; got != queued {
		t.Fatalf("after the late stop the outpost's agent took %q next, want the words that waited", got)
	}
	t.Logf("(2) a stop for the first run that came during the second was refused with %q, and the second run, its call and the words that waited all went on", *refused.Error)

	rules := phone.do("approval_rules", "rules-1", homegateway.HomeGatewayApprovalRules{Cmd: "approval_rules", RequestID: "rules-1"}).Rules
	if len(rules) != 1 || rules[0].Pattern != "git push *" || rules[0].MadeIn != session {
		t.Fatalf("the phone lists rules %+v, want the one git push * rule made in the outpost's chat", rules)
	}
	phone.do("revoke", "revoke-1", homegateway.HomeGatewayApprovalRuleRevoke{Cmd: "approval_rule_revoke", RequestID: "revoke-1", ID: rules[0].ID})
	if left := phone.do("approval_rules", "rules-2", homegateway.HomeGatewayApprovalRules{Cmd: "approval_rules", RequestID: "rules-2"}).Rules; len(left) != 0 {
		t.Fatalf("after its revoke the phone lists rules %+v, want none", left)
	}
	t.Log("(3) the phone listed and revoked the rule the outpost's chat kept at the home")

	screen.awaitRows(countTag("turn", 3))
	gated, _ := acpGate(t)
	phone.say(session, "words-4", gated)
	pair.Outpost.AwaitACPRead(acpPrompt)
	screen.awaitRows(countTag("user", 4))
	phone.do("stop", "stop-1", homegateway.HomeGatewayChatStop{Cmd: "chat_stop", RequestID: "stop-1", SessionID: session, Target: phoneStopTarget(screen)})
	pair.Outpost.AwaitACPRead(acpCancel)
	screen.awaitRows(countTag("notice", 1))
	screen.awaitState(func(s protocol.ChatState) bool { return s.Status == protocol.ChatStatusIdle })
	phone.do("continue", "continue-1", homegateway.HomeGatewayChatContinue{Cmd: "chat_continue", RequestID: "continue-1", SessionID: session})
	if got := pair.Outpost.AwaitACPRead(acpPrompt).Text; !strings.HasPrefix(got, "The user stopped your last turn.") {
		t.Fatalf("continuing the outpost's chat sent %q, want it told the user stopped its last turn", got)
	}
	t.Log("(4) the phone stopped the run it saw and continued it")

	screen.awaitState(func(s protocol.ChatState) bool { return s.Status == protocol.ChatStatusIdle })
	pasted := testworld.NoisePNG(t, 1, 40, 30)
	picture := uuid.NewString()
	if _, err := pair.Home.TrustedApp().Attachment(protocol.AttachmentPutMessage{
		Cmd: protocol.CmdAttachmentPut, Owner: protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindChat, ID: session},
		AttachmentID: picture, Name: "Screenshot.png", DataBase64: base64.StdEncoding.EncodeToString(pasted), Final: true,
	}); err != nil {
		t.Fatalf("paste into the outpost's chat: %v", err)
	}
	gated, _ = acpGate(t)
	phone.say(session, "words-5", gated)
	pair.Outpost.AwaitACPRead(acpPrompt)
	screen.awaitRows(countTag("user", 5))
	if r := testworld.Request(app, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-6", SessionID: protocol.SessionID(session), Pictures: []string{picture}, AfterTurn: protocol.Ptr(true)},
		protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == "words-6" }); !r.Success {
		t.Fatalf("a picture that waits for the run's end on the outpost: %s", protocol.Deref(r.Error))
	}
	phone.do("stop", "stop-2", homegateway.HomeGatewayChatStop{Cmd: "chat_stop", RequestID: "stop-2", SessionID: session, Target: phoneStopTarget(screen)})
	pair.Outpost.AwaitACPRead(acpCancel)
	screen.awaitState(func(s protocol.ChatState) bool { return s.Status == protocol.ChatStatusIdle })
	if shown := phone.picture(session, picture); !bytes.Equal(shown, pasted) {
		t.Fatalf("the phone read %d bytes of the outpost chat's picture, want the %d pasted at the home", len(shown), len(pasted))
	}
	if sent := phone.do("the returned picture", "words-7", homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: "words-7", SessionID: session, Pictures: []string{picture}}); !sent.Delivered {
		t.Fatalf("the returned picture from the phone to the outpost's chat: %s", protocol.Deref(sent.Message))
	}
	if got := pair.Outpost.AwaitACPRead(acpPrompt); !slices.Equal(got.Images, []string{base64.StdEncoding.EncodeToString(pasted)}) {
		t.Fatalf("the outpost's agent took %q with %d images, want the picture that the stop returned", got.Text, len(got.Images))
	}
	screen.awaitRows(countTag("user", 6))
	t.Log("(5) the phone's stop returned a picture that waited, and the phone showed it and sent it again")

	pair.Disconnect()
	lost := phone.courierEnded("phone-1")
	mark = app.EventCount()
	pair.Reconnect()
	stopRetries := pair.Home.FireTimers(bridge.RetryTimer)
	returned := outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()
	if protocol.Deref(lost.Outpost) != returned.ID {
		t.Fatalf("losing the outpost ended the phone's courier with %+v, want it naming outpost %s", lost, returned.ID)
	}
	back := screen.resumeOver(phone, session)
	phone.say(session, "words-8", "back again")
	if gap := back.next(); gap.N != screen.n+1 || gap.Fresh {
		t.Fatalf("after the outpost returned the phone got n %d fresh %v, want only the gap from n %d", gap.N, gap.Fresh, screen.n+1)
	}
	back.ack()
	back.awaitRows(countTag("user", 7))
	t.Logf("(6) losing the outpost ended the phone's courier with %q, and the watch resumed from n %d once it returned", lost.Reason, screen.n)
}
