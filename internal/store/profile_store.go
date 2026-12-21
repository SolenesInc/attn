package store

import (
	"errors"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/protocol"
)

var ErrProfileRequired = errors.New("profile_id is required")

type ProfileStore struct {
	store     *Store
	profileID string
}

func (s *Store) ForProfile(profileID string) ProfileStore {
	return ProfileStore{store: s, profileID: strings.TrimSpace(profileID)}
}

func (p ProfileStore) ProfileID() string {
	return p.profileID
}

func (p ProfileStore) valid() bool {
	return p.store != nil && p.profileID != ""
}

func (p ProfileStore) ListSessions(stateFilter string) []*protocol.Session {
	if !p.valid() {
		return nil
	}
	return p.store.ListForProfile(p.profileID, stateFilter)
}

func (p ProfileStore) GetSession(id protocol.SessionID) *protocol.Session {
	if !p.valid() {
		return nil
	}
	session := p.store.Get(id)
	if session == nil || session.ProfileID != p.profileID {
		return nil
	}
	return session
}

func (p ProfileStore) SessionLedger(query SessionLedgerQuery) (SessionLedgerPage, error) {
	if !p.valid() {
		return SessionLedgerPage{}, ErrProfileRequired
	}
	query.ProfileID = p.profileID
	return p.store.SessionLedger(query)
}

func (p ProfileStore) RecordFileActivity(activity FileActivity) {
	if !p.valid() {
		return
	}
	activity.ProfileID = p.profileID
	p.store.RecordFileActivity(activity)
}

func (p ProfileStore) CatchUpFileActivity(activity FileActivity) {
	if !p.valid() {
		return
	}
	activity.ProfileID = p.profileID
	p.store.CatchUpFileActivity(activity)
}

func (p ProfileStore) GetRecentFiles() []protocol.FileActivity {
	if !p.valid() {
		return nil
	}
	return p.store.GetRecentFiles(p.profileID)
}

func (p ProfileStore) DeleteFileActivity(host string, paths ...string) {
	if !p.valid() {
		return
	}
	p.store.DeleteFileActivity(p.profileID, host, paths...)
}

func (p ProfileStore) UpsertRecentLocation(host, path, repoRoot string) {
	if !p.valid() {
		return
	}
	p.store.UpsertRecentLocation(p.profileID, host, path, repoRoot)
}

func (p ProfileStore) GetRecentLocations(limit int, homeOnly bool) []*protocol.RecentLocation {
	if !p.valid() {
		return nil
	}
	return p.store.GetRecentLocations(p.profileID, limit, homeOnly)
}

func (p ProfileStore) AddModelCall(reportID string, call protocol.ModelCall) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.AddModelCall(p.profileID, reportID, call)
}

func (p ProfileStore) ModelCalls(filter ModelCallFilter) ([]protocol.ModelCall, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ModelCalls(p.profileID, filter)
}

func (p ProfileStore) TaskCosts(since time.Time) ([]protocol.TaskCost, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.TaskCosts(p.profileID, since)
}

func (p ProfileStore) PhonePairings() ([]PhonePairing, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.PhonePairingsForProfile(p.profileID)
}

func (p ProfileStore) ActivePhonePairings(now time.Time) ([]PhonePairing, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ActivePhonePairingsForProfile(p.profileID, now)
}

func (p ProfileStore) SetPhonePushBell(bell PhonePushBell) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	bell.ProfileID = p.profileID
	return p.store.SetPhonePushBell(bell)
}

func (p ProfileStore) ClearPhonePushBell(deviceID, sessionID string) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.ClearPhonePushBell(p.profileID, deviceID, sessionID)
}

func (p ProfileStore) LivePhonePushBells(now time.Time) ([]PhonePushBell, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.LivePhonePushBells(p.profileID, now)
}

func (p ProfileStore) LiveSessionPhonePushBells(sessionID string, now time.Time) ([]PhonePushBell, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.LiveSessionPhonePushBells(p.profileID, sessionID, now)
}

func (p ProfileStore) Bots() ([]bot.Bot, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.Bots(p.profileID)
}

func (p ProfileStore) BotOfSession(id protocol.SessionID) (bot.Bot, bool, error) {
	if !p.valid() {
		return bot.Bot{}, false, ErrProfileRequired
	}
	b, ok, err := p.store.BotOfSession(id)
	if err != nil || !ok || b.ProfileID != p.profileID {
		return bot.Bot{}, false, err
	}
	return b, true, nil
}

func (p ProfileStore) ListNotifications() ([]NotificationRecord, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ListNotifications(p.profileID)
}

func (p ProfileStore) UnreadNotificationCount() (int, error) {
	if !p.valid() {
		return 0, ErrProfileRequired
	}
	return p.store.UnreadNotificationCount(p.profileID)
}

func (p ProfileStore) UnreadCriticalNotifications() (int, string, error) {
	if !p.valid() {
		return 0, "", ErrProfileRequired
	}
	return p.store.UnreadCriticalNotifications(p.profileID)
}

func (p ProfileStore) MarkNotificationRead(id string, now time.Time, readFact ...string) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.MarkNotificationRead(p.profileID, id, now, readFact...)
}

func (p ProfileStore) MarkAllNotificationsRead(now time.Time, readFact ...string) ([]string, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.MarkAllNotificationsRead(p.profileID, now, readFact...)
}

func (p ProfileStore) PairedSenders() ([]protocol.PairedSender, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.PairedSenders(p.profileID)
}

func (p ProfileStore) RemovePairedSender(idOrName string, facts ...BusEvent) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.RemovePairedSender(p.profileID, idOrName, facts...)
}

func (p ProfileStore) Setting(key string) string {
	if !p.valid() {
		return ""
	}
	return p.store.ProfileSetting(p.profileID, key)
}

func (p ProfileStore) SetSetting(key, value string, facts ...BusEvent) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.SetProfileSetting(p.profileID, key, value, facts...)
}

func (p ProfileStore) ApprovalRules() ([]protocol.ApprovalRule, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ApprovalRules(p.profileID)
}

func (p ProfileStore) RevokeApprovalRule(id string) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.RevokeApprovalRule(p.profileID, id)
}

func (p ProfileStore) Vents() ([]Vent, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.Vents(p.profileID)
}

func (p ProfileStore) LiveArtifacts() ([]Artifact, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.LiveArtifacts(p.profileID)
}
