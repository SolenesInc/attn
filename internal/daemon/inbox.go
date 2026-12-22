package daemon

import (
	"context"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

func (d *Daemon) sendToInbox(item inbox.Item) (inbox.Receipt, error) {
	if item.ID == "" {
		item.ID = uuid.NewString()
	}
	beforeSave := d.clock.Now()
	id, err := d.store.PutInbox(item, d.clock.Wall())
	if err != nil {
		return inbox.Receipt{}, err
	}
	return d.deliverSavedInbox(item.To, id, beforeSave), nil
}
func (d *Daemon) deliverSavedInbox(to who.Address, id string, beforeSave time.Time) inbox.Receipt {
	receipt, err := d.deliverInbox(context.Background(), to)
	receipt.ItemID = id
	if err != nil {
		d.logf("inbox: item %s saved for %s; delivery deferred: %v", id, to, err)
		receipt.Detail = "queued (item saved; delivery deferred)"
		return receipt
	}
	if !receipt.Rang && d.inboxItemRungSince(id, beforeSave) {
		receipt.Rang, receipt.Outstanding, receipt.Detail = true, false, "notified"
		if holder := d.inboxHolder(to); holder != nil {
			receipt.Detail = "notified " + sessionDisplayName(holder)
		}
	}
	return receipt
}
func (d *Daemon) inboxItemRungSince(id string, since time.Time) bool {
	item, found, err := d.store.InboxItem(id)
	if err != nil || !found {
		return false
	}
	notified, err := time.Parse(time.RFC3339Nano, item.NotifiedAt)
	return err == nil && !notified.Before(since)
}
func (d *Daemon) kickInboxAfterCommit(addresses ...who.Address) {
	for _, a := range addresses {
		d.kickInbox(a)
	}
}
func memberAddress(key string) (who.Address, error) {
	k, err := who.ParseMemberKey(key)
	if err != nil {
		return who.Address{}, err
	}
	return who.Member(k).Address(), nil
}

func (d *Daemon) partyOfSession(id protocol.SessionID) who.Party {
	if member, bound := d.crewMemberBoundToSession(id); bound {
		return who.Member(member.Key)
	}
	return who.Session(id)
}

func (d *Daemon) replyTo(p who.Party) string {
	if key, member := p.Member(); member {
		return d.crewMemberName(key.String())
	}
	id, _ := p.Session()
	return shortSessionID(id)
}

func (d *Daemon) withdrawFromInbox(to who.Address, kind inbox.Kind, key string) error {
	if err := d.store.WithdrawInbox(to, kind, key); err != nil {
		return err
	}
	d.kickInbox(to)
	return nil
}

// addresseeName names who address a reaches: the live session that holds it, else the crew member it starts; false for a
// seed's tender with neither.
func (d *Daemon) addresseeName(a who.Address) (string, bool) {
	if holder := d.inboxHolder(a); holder != nil {
		return d.partyView(d.partyOfSession(holder.ID)).Name, true
	}
	key, member := a.Member()
	if seedID, tender := a.TenderOf(); tender {
		seed, _, err := d.readSeed(seedID)
		if err != nil {
			return "", false
		}
		key, member = seed.Tender.Member()
	}
	if member {
		return d.crewMemberName(key.String()), true
	}
	return "", false
}

func (d *Daemon) inboxAddressOf(sessionID protocol.SessionID) who.Address {
	if member, bound := d.crewMemberBoundToSession(sessionID); bound {
		return who.Member(member.Key).Address()
	}
	return who.ToSession(sessionID)
}
func (d *Daemon) workMailOf(sessionID protocol.SessionID) (who.Address, bool) {
	if stake, ok := d.tendedStakeOf(sessionID); ok {
		return who.ToTenderOf(stake.ID), true
	}
	if d.store.Get(sessionID) == nil {
		return who.Address{}, false
	}
	return d.inboxAddressOf(sessionID), true
}

func (d *Daemon) tendedStakeOf(sessionID protocol.SessionID) (garden.Seed, bool) {
	stake, ok := d.gardenDispatchCrown(sessionID)
	if !ok {
		return garden.Seed{}, false
	}
	seed, _, err := d.readSeed(stake)
	if err != nil || seed.Tender != d.partyOfSession(sessionID) {
		return garden.Seed{}, false
	}
	return seed, true
}

func (d *Daemon) inboxRoleAddresses(sessionID protocol.SessionID) []who.Address {
	addresses := []who.Address{who.ToSession(sessionID)}
	if member, bound := d.crewMemberBoundToSession(sessionID); bound {
		addresses = append(addresses, who.Member(member.Key).Address())
	}
	return addresses
}

func (d *Daemon) inboxAddressesOf(sessionID protocol.SessionID) ([]who.Address, error) {
	addresses := []who.Address{who.ToSession(sessionID)}
	members, _, err := d.readCrewMembers()
	if err != nil {
		return nil, err
	}
	var member who.Party
	for _, candidate := range members {
		if candidate.BindingSession == sessionID && d.crewBindingLive(candidate) {
			member = who.Member(candidate.Key)
			addresses = append(addresses, who.Member(candidate.Key).Address())
			break
		}
	}
	pending, err := d.store.PendingSeedInboxAddresses()
	if err != nil {
		return nil, err
	}
	for _, address := range pending {
		seedID, _ := address.TenderOf()
		seed, _, err := d.readSeed(seedID)
		if err != nil {
			d.logf("inbox: skip pending seed %s for session %s: %v", seedID, sessionID, err)
			continue
		}
		if key, ok := member.Member(); seed.Tender == who.Session(sessionID) || (ok && seed.Tender == member && d.crewProfileID(key.String()) == seed.ProfileID) {
			addresses = append(addresses, address)
		}
	}
	return addresses, nil
}
func (d *Daemon) kickSessionInboxAddresses(sessionID protocol.SessionID) {
	d.goHeld("inbox-session-ready", func(context.Context) {
		addresses, err := d.inboxAddressesOf(sessionID)
		if err != nil {
			d.logf("inbox: addresses of %s: %v", sessionID, err)
			return
		}
		d.kickInboxAfterCommit(addresses...)
	})
}
