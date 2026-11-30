package daemon

import (
	"cmp"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const (
	notificationKindSupervisorClosed = "supervisor_closed"
	notificationActionResumeSession  = "resume_session"
)

func supervisorCloseNotificationID(session protocol.SessionID) string {
	return notificationKindSupervisorClosed + ":" + string(session)
}

func (d *Daemon) notifySupervisorClose(session protocol.SessionID, reason string) {
	entry := d.store.SessionLedgerEntry(session)
	if entry == nil {
		return
	}
	record, created, err := d.store.RaiseNotification(store.NotificationRecord{
		ID:         supervisorCloseNotificationID(session),
		Kind:       notificationKindSupervisorClosed,
		Severity:   store.NotificationInfo,
		Title:      "attn closed " + cmp.Or(protocol.Deref(entry.MemberName), entry.Label, "untitled session"),
		Body:       "It closed because " + reason + ". Nothing is lost: Resume brings it back.",
		Actions:    []store.NotificationAction{{Kind: notificationActionResumeSession, Label: "Resume", TargetID: session}},
		SourceKind: "session",
		SourceID:   string(session),
		ProfileID:  entry.ProfileID,
	}, d.clock.Now())
	if err != nil {
		d.logf("notifications: add supervisor-close notification for %s: %v", session, err)
		return
	}
	if created {
		d.publishFact(FactNotificationCreated, record.ID, nil)
	}
}

func (d *Daemon) resolveSupervisorClose(session protocol.SessionID) {
	id := supervisorCloseNotificationID(session)
	resolved, err := d.store.ResolveNotification(id, d.clock.Now())
	if err != nil {
		d.logf("notifications: resolve supervisor-close notification for %s: %v", session, err)
		return
	}
	if resolved {
		d.publishFact(FactNotificationRead, id, nil)
	}
}
