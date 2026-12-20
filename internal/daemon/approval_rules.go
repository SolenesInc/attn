package daemon

import (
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

func chatResult(request string, rules []protocol.ApprovalRule, err error) protocol.ChatResultMessage {
	result := protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: request, Success: err == nil, Rules: rules}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return result
}
