package daemon

import (
	"context"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) handleApprovalRules(client *wsClient, msg *protocol.ApprovalRulesMessage) {
	rules, err := d.store.ApprovalRules(client.selectedProfile())
	d.sendToClient(client, chatResult(msg.RequestID, rules, err))
}

func (d *Daemon) handleApprovalRuleRevoke(client *wsClient, msg *protocol.ApprovalRuleRevokeMessage) {
	err := d.store.RevokeApprovalRule(client.selectedProfile(), msg.ID)
	d.sendToClient(client, chatResult(msg.RequestID, nil, err))
}

func (d *Daemon) keepApprovalRules(ctx context.Context, msg protocol.ApprovalRulesKeepMessage) (protocol.ApprovalRulesKeepResult, error) {
	origin, remote := OriginOf(ctx)
	if remote && d.sessionHost(msg.SessionID) != origin.Host {
		return protocol.ApprovalRulesKeepResult{}, fmt.Errorf("session %s does not run on %s", msg.SessionID, origin.Name)
	}
	session := d.store.Get(msg.SessionID)
	if session == nil {
		return protocol.ApprovalRulesKeepResult{}, fmt.Errorf("session %s is not open", msg.SessionID)
	}
	kept, err := d.store.KeepApprovalRules(session.ProfileID, msg.SessionID, msg.Scope, msg.Tool, msg.Patterns, time.Now())
	return protocol.ApprovalRulesKeepResult{Rules: kept}, err
}

func chatResult(request string, rules []protocol.ApprovalRule, err error) protocol.ChatResultMessage {
	result := protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: request, Success: err == nil, Rules: rules}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return result
}
