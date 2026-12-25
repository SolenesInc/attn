package daemon

import (
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

// Tripwire: of 651 production inbox attempts from 2026-08-11 to 2026-11-04, 649 covered at most 6 items.
const startCauseListLimit = 8

func (d *Daemon) inboxStartCause(a who.Address) (string, error) {
	deliveries, err := d.store.UnreadInboxDeliveries(a)
	if err != nil {
		return "", err
	}
	var lines []string
	unlisted := 0
	tools := d.addressCarriesAgentTools(a)
	for _, delivery := range deliveries {
		if inbox.UsersVoice(delivery.Item.Kind, delivery.Peer) {
			return "", nil
		}
		if delivery.Item.Attempts >= inbox.MaxAttempts {
			continue
		}
		line := d.startCauseLine(delivery, tools)
		if line == "" || len(lines) == startCauseListLimit {
			unlisted++
			continue
		}
		lines = append(lines, "- "+line)
	}
	if len(lines) == 0 {
		return "", nil
	}
	if unlisted > 0 {
		lines = append(lines, "- "+prompts.RenderText("session", "start-cause-more", prompts.Values{"count": strconv.Itoa(unlisted)}))
	}
	return strings.Join(lines, "\n"), nil
}

func (d *Daemon) startCauseLine(delivery store.InboxDelivery, tools bool) string {
	switch delivery.Item.Kind {
	case inbox.SeedUpdate:
		return mailboxItemContent(delivery, tools)
	case inbox.Notice:
		return delivery.Item.Hint
	case inbox.AutomationMessage:
		return prompts.RenderText("session", "start-cause-automation", prompts.Values{"definition": delivery.Item.Hint})
	case inbox.PeerMessage:
		if delivery.Peer != nil {
			return prompts.RenderText("session", "start-cause-message", prompts.Values{"sender": d.peerSenderName(delivery.Peer.Sender)})
		}
	}
	return ""
}

func (d *Daemon) peerSenderName(sender who.Actor) string {
	if party, ok := sender.Party(); ok {
		if key, member := party.Member(); member {
			return d.crewMemberName(key.String())
		}
		id, _ := party.Session()
		return d.launchRequester(id, "another agent")
	}
	return d.actorName(sender)
}
