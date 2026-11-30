package appserver

import (
	"context"
	"strings"

	"github.com/victorarias/attn/internal/effectrpc"
	"github.com/victorarias/attn/internal/protocol"
)

type conversationKind uint8

const (
	rootConversation conversationKind = iota
	workerConversation
	hostedSubagentConversation
	forkConversation
)

type listedConversation struct {
	ID    string `json:"id"`
	Title string `json:"title"`
	Fork  *struct {
		Of string `json:"of"`
		At int64  `json:"at"`
	} `json:"fork"`
	Lineage *struct {
		Parent string `json:"parent"`
		Root   string `json:"root"`
		Title  string `json:"title"`
		Task   string `json:"task"`
	} `json:"lineage"`
	Model *serverSelection `json:"model"`
}

func (c listedConversation) kind() conversationKind {
	if c.Lineage != nil {
		if c.Lineage.Task != "" {
			return workerConversation
		}
		if c.Lineage.Root != "" && c.Lineage.Root != c.ID {
			return hostedSubagentConversation
		}
	}
	if c.Fork != nil && c.Fork.Of != "" {
		return forkConversation
	}
	return rootConversation
}

func (c listedConversation) workerTitle() string {
	if c.Lineage != nil && strings.TrimSpace(c.Lineage.Title) != "" {
		return strings.TrimSpace(c.Lineage.Title)
	}
	return strings.TrimSpace(c.Title)
}

func (p *serverConnection) holder(conversation string) protocol.SessionID {
	id, _ := p.holderWithLink(conversation)
	return id
}

func (p *serverConnection) holderWithLink(conversation string) (protocol.SessionID, *Link) {
	for _, l := range p.peers() {
		if session := l.holder(conversation); session != "" {
			return session, l
		}
	}
	return "", nil
}

func (p *serverConnection) listConversations(ctx context.Context, c *effectrpc.Client) ([]listedConversation, error) {
	var listed []listedConversation
	callCtx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	return listed, c.Call(callCtx, "conversation/list", nil, &listed)
}

func (l *Link) findListedConversation(ctx context.Context, c *effectrpc.Client, conversation string) (listedConversation, bool, error) {
	var listed []listedConversation
	callCtx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	if err := c.Call(callCtx, "conversation/list", nil, &listed); err != nil {
		return listedConversation{}, false, err
	}
	for _, each := range listed {
		if each.ID == conversation {
			return each, true, nil
		}
	}
	return listedConversation{}, false, nil
}
