package enginecompare_test

import (
	"maps"
	"time"

	"github.com/victorarias/attn/internal/storeplay"
)

func (p picker) notificationProfile() string {
	return p.one(madeUpDefaultProfile, "profile-work", "profile-work", "", "profile-broken", "nobody")
}

func (p picker) notificationID() string {
	return p.one("n-1", "n-2", "n-3", "n-4", "n-5", "n-bad", "nothing")
}

func (p picker) notificationFact() string {
	return p.one("", "", "notification.created", "notification.read")
}

func (p picker) notification(id string) map[string]any {
	record := map[string]any{"ID": id, "Kind": p.text(), "Severity": p.one("", "info", " WARNING ", "Critical", "critical", "loud"), "Title": p.text(), "Body": p.text(),
		"Detail": p.text(), "Trigger": p.text(), "Impact": p.text(), "Cause": p.text(), "Diagnostic": p.text(), "SourceKind": p.text(), "SourceID": p.text(),
		"ProfileID": p.one(madeUpDefaultProfile, "profile-work", "")}
	if p.flip() {
		record["Actions"] = p.some(2, func() any {
			return map[string]any{"kind": p.text(), "label": p.text(), "target_id": p.session()}
		})
	}
	return record
}

func init() {
	added := 0
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"AddNotification": func(p picker) []any {
			added++
			at := time.Date(2025, 1, 1, 0, 0, p.Intn(100), added, time.UTC).Format(time.RFC3339Nano)
			return []any{p.notification(""), at, p.notificationFact()}
		},
		"EnsureNotification": func(p picker) []any {
			return []any{p.notification(p.one("", "n-1", "n-2", "n-3", "n-4", "n-5")), p.at(), p.notificationFact()}
		},
		"RaiseNotification": func(p picker) []any {
			return []any{p.notification(p.one("", "n-1", "n-2", "n-3", "n-4", "n-5")), p.at(), p.notificationFact()}
		},
		"ListNotifications":           func(p picker) []any { return []any{p.notificationProfile()} },
		"UnreadNotificationCount":     func(p picker) []any { return []any{p.notificationProfile()} },
		"UnreadCriticalNotifications": func(p picker) []any { return []any{p.notificationProfile()} },
		"ResolveNotification": func(p picker) []any {
			return []any{p.notificationID(), p.at(), p.notificationFact()}
		},
		"GetNotification": func(p picker) []any { return []any{p.notificationID()} },
		"MarkNotificationRead": func(p picker) []any {
			return []any{p.notificationProfile(), p.notificationID(), p.at(), p.notificationFact()}
		},
		"MarkAllNotificationsRead": func(p picker) []any {
			return []any{p.notificationProfile(), p.at(), p.notificationFact()}
		},
	})
	madeUpStoreSeeds = append(madeUpStoreSeeds, storeplay.Seed{File: "home", SQL: `INSERT INTO notifications (id, kind, severity, title, actions_json, profile_id, created_at, read_at) VALUES
		('n-1', 'k', 'critical', 'work <1>', '[{"kind":"open_session","label":"Open","target_id":"there"}]', 'profile-work', '2025-01-01T00:00:00.000000000Z', ''),
		('n-2', 'k', 'info', 'read', 'null', 'profile-00000000-0000-0000-0000-000000000000', '2025-01-01T00:00:00.000000000Z', '2025-01-02T00:00:00.000000000Z'),
		('n-3', 'k', 'warning', 'everywhere', '[]', '', '2025-01-01T00:00:00.000000000Z', ''),
		('n-bad', 'k', ' CRITICAL', 'damaged', '[null,{"kind":null,"more":1}]', 'profile-broken', 'soon', '')`})
}
