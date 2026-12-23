package daemon

import (
	"context"
	"encoding/base64"
	"errors"
	"sync"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

const homeGatewayChatAPI = 34

// homeGatewayQueueTripwire is the chat bytes held for a phone that stopped reading, past which its link ends; the phone
// connects again and resumes. Unacknowledged courier messages add at most courier.SendAhead and one message per chat
// watched. Across the 7 chats in a production log, the largest default page was 143 KB deflated and the largest whole
// chat 146 KB (2026-12-22).
const homeGatewayQueueTripwire = 8 << 20

var errPhoneBehind = errors.New("the phone stopped reading")

type homeGatewayQueue struct {
	mu       sync.Mutex
	messages [][]byte
	bytes    int
	arrived  chan struct{}
	behind   chan struct{}
}

func newHomeGatewayQueue() *homeGatewayQueue {
	return &homeGatewayQueue{arrived: make(chan struct{}, 1), behind: make(chan struct{})}
}

func (q *homeGatewayQueue) add(message []byte) {
	q.mu.Lock()
	defer q.mu.Unlock()
	select {
	case <-q.behind:
		return
	default:
	}
	if q.bytes > homeGatewayQueueTripwire {
		q.messages = nil
		close(q.behind)
		pausepoint.At(pausepoint.HomeGatewayPhoneBehind)
		return
	}
	q.messages = append(q.messages, message)
	q.bytes += len(message)
	select {
	case q.arrived <- struct{}{}:
	default:
	}
}

func (q *homeGatewayQueue) take() ([]byte, bool) {
	q.mu.Lock()
	defer q.mu.Unlock()
	if len(q.messages) == 0 {
		return nil, false
	}
	message := q.messages[0]
	q.messages[0] = nil
	q.messages = q.messages[1:]
	q.bytes -= len(message)
	return message, true
}

func (d *Daemon) homeGatewaySendQueued(ctx context.Context, conn *homeGatewayConn) {
	for {
		select {
		case <-ctx.Done():
			return
		case <-conn.chatQueue.arrived:
		}
		for message, ok := conn.chatQueue.take(); ok; message, ok = conn.chatQueue.take() {
			if err := conn.sendRaw(message); err != nil {
				return
			}
		}
	}
}

func (d *Daemon) homeGatewayQueueMessage(conn *homeGatewayConn, message any) {
	frame, err := homeGatewayMarshal(message)
	if err != nil {
		d.logf("Home Gateway: phone %s: %v", conn.phone.PhoneID, err)
		return
	}
	conn.chatQueue.add(frame)
}

func (d *Daemon) homeGatewayChatWatches(conn *homeGatewayConn) *chatWatches {
	return d.newChatWatches(conn, conn.chatQueue.add,
		func(ended protocol.CourierEndedEvent) {
			d.homeGatewayQueueMessage(conn, homegateway.HomeGatewayCourierEnded{Event: "courier_ended", Courier: ended.Courier, Reason: ended.Reason, Outpost: ended.Outpost})
		},
		func() {})
}

func (d *Daemon) homeGatewayChatWatch(conn *homeGatewayConn, command homegateway.HomeGatewayChatWatch) error {
	conn.chats.watch(conn.ctx, conn.phone.ProfileID, protocol.ChatWatchMessage{Cmd: protocol.CmdChatWatch, SessionID: protocol.SessionID(command.SessionID), Courier: command.Courier, Resume: command.Resume})
	return nil
}

func (d *Daemon) homeGatewayCourierAck(conn *homeGatewayConn, command homegateway.HomeGatewayCourierAck) error {
	conn.chats.ack(command.Courier, command.Applied)
	return nil
}

func (d *Daemon) homeGatewayCourierClose(conn *homeGatewayConn, command homegateway.HomeGatewayCourierClose) error {
	conn.chats.close(command.Courier)
	return nil
}

func (d *Daemon) homeGatewayChatRows(conn *homeGatewayConn, command homegateway.HomeGatewayChatRows) error {
	failed := func(err error) {
		d.homeGatewayQueueMessage(conn, homegateway.HomeGatewayChatRowsResult{Event: "chat_rows_result", RequestID: command.RequestID, Error: err.Error()})
	}
	if command.RequestID == "" {
		failed(errors.New("chat_rows needs a request_id"))
		return nil
	}
	asked := protocol.ChatRowsMessage{
		Cmd: protocol.CmdChatRows, SessionID: protocol.SessionID(command.SessionID), RequestID: protocol.Ptr(command.RequestID),
		From: command.From, To: command.To, Limit: command.Limit, Work: command.Work, Waiting: command.Waiting,
	}
	d.life.Go("chatRows", func() { conn.chats.rows(conn.ctx, conn.phone.ProfileID, asked, failed) })
	return nil
}

func (d *Daemon) homeGatewayChatPictureLater(conn *homeGatewayConn, command homegateway.HomeGatewayChatPicture) error {
	d.life.Go("homeGatewayChatPicture", func() { _ = d.homeGatewayChatPicture(conn, command) })
	return nil
}

func (d *Daemon) homeGatewayChatPicture(conn *homeGatewayConn, command homegateway.HomeGatewayChatPicture) error {
	d.home.attachmentMu.Lock()
	mediaType, file, err := d.chatPictureFile(conn.phone.ProfileID, protocol.SessionID(command.SessionID), command.PictureID)
	if err == nil {
		mediaType, file, err = phonePicture(mediaType, file)
	}
	d.home.attachmentMu.Unlock()
	var chunk []byte
	var size int
	if err == nil {
		chunk, size, err = homeGatewayImageChunk(file, "the picture "+command.PictureID, command.Offset)
	}
	if err != nil {
		return homeGatewaySend(conn, homegateway.HomeGatewayChatPictureError{Event: "chat_picture_error", RequestID: command.RequestID, Message: err.Error()})
	}
	return homeGatewaySend(conn, homegateway.HomeGatewayChatPictureChunk{
		Event:      "chat_picture_chunk",
		RequestID:  command.RequestID,
		Offset:     command.Offset,
		Size:       size,
		MimeType:   mediaType,
		DataBase64: base64.StdEncoding.EncodeToString(chunk),
	})
}

func (d *Daemon) homeGatewayChatStop(conn *homeGatewayConn, command homegateway.HomeGatewayChatStop) error {
	session := protocol.SessionID(command.SessionID)
	return d.homeGatewayAnswerChat(conn, session, command.RequestID, protocol.ChatStopMessage{
		Cmd: protocol.CmdChatStop, RequestID: command.RequestID, SessionID: session,
		Target: &protocol.ChatStopTarget{Conversation: command.Target.Conversation, Entry: command.Target.Entry},
	})
}

func (d *Daemon) homeGatewayChatContinue(conn *homeGatewayConn, command homegateway.HomeGatewayChatContinue) error {
	session := protocol.SessionID(command.SessionID)
	return d.homeGatewayAnswerChat(conn, session, command.RequestID, protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: command.RequestID, SessionID: session})
}

func (d *Daemon) homeGatewayAnswerChat(conn *homeGatewayConn, session protocol.SessionID, request string, msg protocol.Placed) error {
	if _, err := d.chatProfileFor(conn.phone.ProfileID, session); err != nil {
		return homeGatewaySend(conn, homeGatewayChatResult(request, nil, err))
	}
	d.life.Go("homeGatewayAnswerChat", func() {
		_, err := Call[chatAnswer](d.life.Context(), d.router(), msg)
		_ = homeGatewaySend(conn, homeGatewayChatResult(request, nil, err))
	})
	return nil
}

func (d *Daemon) homeGatewayApprovalRules(conn *homeGatewayConn, command homegateway.HomeGatewayApprovalRules) error {
	rules, err := d.profileStore(conn.phone.ProfileID).ApprovalRules()
	return homeGatewaySend(conn, homeGatewayChatResult(command.RequestID, rules, err))
}

func (d *Daemon) homeGatewayApprovalRuleRevoke(conn *homeGatewayConn, command homegateway.HomeGatewayApprovalRuleRevoke) error {
	err := d.profileStore(conn.phone.ProfileID).RevokeApprovalRule(command.ID)
	return homeGatewaySend(conn, homeGatewayChatResult(command.RequestID, nil, err))
}

func homeGatewayChatResult(request string, rules []protocol.ApprovalRule, err error) homegateway.HomeGatewayChatResult {
	result := homegateway.HomeGatewayChatResult{Event: "chat_result", RequestID: request}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	for _, rule := range rules {
		result.Rules = append(result.Rules, homegateway.HomeGatewayApprovalRule{
			ID: rule.ID, Tool: rule.Tool, Pattern: rule.Pattern, Scope: homegateway.HomeGatewayApprovalRuleScope(rule.Scope),
			MadeIn: string(rule.MadeIn), MadeAt: protocol.Timestamp(rule.MadeAt).Time().UTC(),
		})
	}
	return result
}

func chatWatchUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayCourierEnded{Event: "courier_ended", Courier: to.Courier, Reason: why}
}

func chatRowsUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayChatRowsResult{Event: "chat_rows_result", RequestID: to.RequestID, Error: why}
}

func chatResultUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayChatResult{Event: "chat_result", RequestID: to.RequestID, Error: &why}
}
