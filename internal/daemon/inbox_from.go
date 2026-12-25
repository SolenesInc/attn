package daemon

import (
	"strings"

	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const (
	askCommandSource = "ask-command/"
	askDefaultKey    = "ask-default/"
	askAnsweredKey   = "ask-answered/"
	askFollowUpKey   = "ask-follow-up/"
)

// ringFrom names what rang: the newest thing a recipient has not read.
func (d *Daemon) ringFrom(untyped []store.InboxDelivery) *protocol.ChatFrom {
	if len(untyped) == 0 {
		return nil
	}
	newest := untyped[len(untyped)-1]
	item := newest.Item
	if newest.Peer != nil {
		return d.fromPeer(*newest.Peer)
	}
	if item.Kind == inbox.SeedUpdate {
		return d.fromSeed(item.Source)
	}
	if id, ok := askOfNotice(item.Item); ok {
		return d.fromAsk(id)
	}
	if seed, tended := item.To.TenderOf(); tended && item.Kind == inbox.Notice && item.Hint != pullRequestWatchHint && item.Notice == nil {
		return d.fromSeed(seed)
	}
	return nil
}

func (d *Daemon) fromPeer(message inbox.Message) *protocol.ChatFrom {
	from := protocol.ChatFrom{Kind: protocol.ChatFromKindSession, Name: d.peerSenderName(message.Sender)}
	sender, isParty := message.Sender.Party()
	if !isParty {
		return &from
	}
	session, _ := sender.Session()
	if member, ok := sender.Member(); ok {
		bound, err := d.crewSessionBoundTo(member.String())
		if err != nil {
			d.logf("inbox: the session of %s: %v", from.Name, err)
		}
		session = bound
	}
	if session != "" {
		from.ID, from.Session = protocol.Ptr(string(session)), protocol.Ptr(session)
	}
	return &from
}

func (d *Daemon) fromSeed(id string) *protocol.ChatFrom {
	from := protocol.ChatFrom{Kind: protocol.ChatFromKindSeed, ID: protocol.Ptr(id), Name: id}
	if seed, _, err := d.readSeed(id); err == nil && seed.Title != "" {
		from.Name = seed.Title
	}
	return &from
}

func (d *Daemon) fromAsk(id string) *protocol.ChatFrom {
	from := protocol.ChatFrom{Kind: protocol.ChatFromKindAsk, ID: protocol.Ptr(id), Name: id}
	if ask, err := d.store.GetAsk(id); err == nil && ask.Subject != "" {
		from.Name = ask.Subject
	}
	return &from
}

func askOfNotice(item inbox.Item) (string, bool) {
	if id, ok := strings.CutPrefix(item.Source, askCommandSource); ok {
		return id, true
	}
	if item.Source == askWithdrawnSource {
		return item.Key, true
	}
	return strings.CutPrefix(item.Key, askDefaultKey)
}
