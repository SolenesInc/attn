package store

import (
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

const phonePushBellsMigration = 1796651671091545

func TestPhonePushBellsMigrationPrefsExpiryAndCleanup(t *testing.T) {
	path := filepath.Join(t.TempDir(), "phone-push-bells.db")
	db, err := OpenDBAtSchemaVersion(path, phonePushBellsMigration-1)
	if err != nil {
		t.Fatal(err)
	}
	var defaultProfileID string
	if err := db.QueryRow(`SELECT id FROM profiles WHERE deleted_at = '' ORDER BY created_at LIMIT 1`).Scan(&defaultProfileID); err != nil {
		t.Fatal(err)
	}
	base := time.Date(2026, 12, 7, 12, 0, 0, 0, time.UTC)
	if _, err := db.Exec(`INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at)
		VALUES ('phone-a', ?, X'01', X'02', 'iPhone', ?, ?)`,
		defaultProfileID, base.Format(time.RFC3339Nano), base.Format(time.RFC3339Nano)); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}

	s, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()

	var indexName string
	if err := s.home.db.QueryRow(`SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_phone_push_bells_session'`).Scan(&indexName); err != nil {
		t.Fatalf("missing idx_phone_push_bells_session after migration: %v", err)
	}

	pairings, err := s.ActivePhonePairings(base)
	if err != nil || len(pairings) != 1 {
		t.Fatalf("ActivePhonePairings after migration = %+v, %v", pairings, err)
	}
	if pairings[0].PushDefault != PhonePushLevelAll || pairings[0].PushPaused || !pairings[0].PushPausedUntil.IsZero() {
		t.Fatalf("migrated pairing prefs = %+v, want default=all unpaused", pairings[0])
	}

	workProfile, _, err := s.CreateProfile("Work")
	if err != nil {
		t.Fatal(err)
	}
	for _, pairing := range []PhonePairing{
		{PhoneID: "phone-b", ProfileID: defaultProfileID, PhoneSignPub: []byte{3}, PhoneNoisePub: []byte{4}, Name: "iPad", CreatedAt: base},
		{PhoneID: "phone-a", ProfileID: workProfile.ID, PhoneSignPub: []byte{1}, PhoneNoisePub: []byte{2}, Name: "iPhone", CreatedAt: base},
	} {
		if err := s.AddPhonePairing(pairing); err != nil {
			t.Fatal(err)
		}
	}

	pauseUntil := base.Add(30 * time.Minute)
	updated, err := s.SetPhonePairingPushPrefs("phone-a", defaultProfileID, PhonePushLevelAttention, true, pauseUntil)
	if err != nil || !updated {
		t.Fatalf("SetPhonePairingPushPrefs = %v, %v", updated, err)
	}
	if updated, err := s.SetPhonePairingPushPrefs("missing", defaultProfileID, PhonePushLevelAll, false, time.Time{}); err != nil || updated {
		t.Fatalf("missing pairing update = %v, %v; want false, nil", updated, err)
	}
	if _, err := s.SetPhonePairingPushPrefs("phone-a", defaultProfileID, "loud", false, time.Time{}); err == nil {
		t.Fatal("expected invalid push level error")
	}

	findPairing := func(list []PhonePairing, phoneID, profileID string) PhonePairing {
		t.Helper()
		for _, p := range list {
			if p.PhoneID == phoneID && p.ProfileID == profileID {
				return p
			}
		}
		t.Fatalf("missing pairing (%s, %s) in %+v", phoneID, profileID, list)
		return PhonePairing{}
	}

	pairings, err = s.ActivePhonePairings(base.Add(10 * time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	defaultPhoneA := findPairing(pairings, "phone-a", defaultProfileID)
	if defaultPhoneA.PushDefault != PhonePushLevelAttention || !defaultPhoneA.PushPaused || !defaultPhoneA.PushPausedUntil.Equal(pauseUntil) {
		t.Fatalf("active timed pause = %+v", defaultPhoneA)
	}
	workPhoneA := findPairing(pairings, "phone-a", workProfile.ID)
	if workPhoneA.PushDefault != PhonePushLevelAll || workPhoneA.PushPaused {
		t.Fatalf("work profile pairing should stay untouched: %+v", workPhoneA)
	}

	pairings, err = s.ActivePhonePairings(pauseUntil)
	if err != nil {
		t.Fatal(err)
	}
	defaultPhoneA = findPairing(pairings, "phone-a", defaultProfileID)
	if defaultPhoneA.PushPaused || !defaultPhoneA.PushPausedUntil.IsZero() {
		t.Fatalf("expired pause should be cleared at now==until: %+v", defaultPhoneA)
	}
	var rawPaused int
	var rawUntil string
	if err := s.home.db.QueryRow(`SELECT push_paused, push_paused_until FROM phone_pairings WHERE device_id = 'phone-a' AND profile_id = ?`, defaultProfileID).Scan(&rawPaused, &rawUntil); err != nil {
		t.Fatal(err)
	}
	if rawPaused != 0 || rawUntil != "" {
		t.Fatalf("expired pause was not purged in sqlite: paused=%d until=%q", rawPaused, rawUntil)
	}

	if _, err := s.SetPhonePairingPushPrefs("phone-a", defaultProfileID, PhonePushLevelNone, false, base.Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	if err := s.home.db.QueryRow(`SELECT push_paused, push_paused_until FROM phone_pairings WHERE device_id = 'phone-a' AND profile_id = ?`, defaultProfileID).Scan(&rawPaused, &rawUntil); err != nil {
		t.Fatal(err)
	}
	if rawPaused != 0 || rawUntil != "" {
		t.Fatalf("paused=false must clear push_paused_until: paused=%d until=%q", rawPaused, rawUntil)
	}

	for _, sess := range []protocol.Session{
		{ID: "sess-close", ProfileID: defaultProfileID, Label: "close", Agent: "claude", Directory: "/tmp", State: protocol.SessionStateIdle, StateSince: base.Format(time.RFC3339), StateUpdatedAt: base.Format(time.RFC3339), LastSeen: base.Format(time.RFC3339)},
		{ID: "sess-remove", ProfileID: defaultProfileID, Label: "remove", Agent: "claude", Directory: "/tmp", State: protocol.SessionStateIdle, StateSince: base.Format(time.RFC3339), StateUpdatedAt: base.Format(time.RFC3339), LastSeen: base.Format(time.RFC3339)},
		{ID: "sess-keep", ProfileID: defaultProfileID, Label: "keep", Agent: "claude", Directory: "/tmp", State: protocol.SessionStateIdle, StateSince: base.Format(time.RFC3339), StateUpdatedAt: base.Format(time.RFC3339), LastSeen: base.Format(time.RFC3339)},
	} {
		copySess := sess
		s.Add(&copySess, copySess.Label)
	}

	shortExpiry := base.Add(15 * time.Minute)
	for _, bell := range []PhonePushBell{
		{ProfileID: defaultProfileID, DeviceID: "", SessionID: "sess-keep", Level: PhonePushLevelAttention},
		{ProfileID: defaultProfileID, DeviceID: "phone-a", SessionID: "sess-keep", Level: PhonePushLevelNone, Until: shortExpiry},
		{ProfileID: defaultProfileID, DeviceID: "phone-b", SessionID: "sess-keep", Level: PhonePushLevelAll},
		{ProfileID: defaultProfileID, DeviceID: "", SessionID: "sess-close", Level: PhonePushLevelNone},
		{ProfileID: defaultProfileID, DeviceID: "phone-a", SessionID: "sess-close", Level: PhonePushLevelAll},
		{ProfileID: defaultProfileID, DeviceID: "", SessionID: "sess-remove", Level: PhonePushLevelNone},
		{ProfileID: workProfile.ID, DeviceID: "phone-a", SessionID: "sess-work", Level: PhonePushLevelNone},
		{ProfileID: workProfile.ID, DeviceID: "", SessionID: "sess-work", Level: PhonePushLevelAttention},
	} {
		if err := s.SetPhonePushBell(bell); err != nil {
			t.Fatal(err)
		}
	}

	keepBells, err := s.LiveSessionPhonePushBells(defaultProfileID, "sess-keep", base.Add(5*time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	if eff, ok := EffectivePhonePushBell(keepBells, "phone-a"); !ok || eff.DeviceID != "phone-a" || eff.Level != PhonePushLevelNone {
		t.Fatalf("EffectivePhonePushBell(phone-a) = %+v, %v; want phone-a none", eff, ok)
	}
	if eff, ok := EffectivePhonePushBell(keepBells, "phone-c"); !ok || eff.DeviceID != "" || eff.Level != PhonePushLevelAttention {
		t.Fatalf("EffectivePhonePushBell(phone-c) = %+v, %v; want session attention", eff, ok)
	}

	keepBells, err = s.LiveSessionPhonePushBells(defaultProfileID, "sess-keep", shortExpiry)
	if err != nil {
		t.Fatal(err)
	}
	if eff, ok := EffectivePhonePushBell(keepBells, "phone-a"); !ok || eff.DeviceID != "" || eff.Level != PhonePushLevelAttention {
		t.Fatalf("after phone-a expiry, EffectivePhonePushBell(phone-a) = %+v, %v; want session attention", eff, ok)
	}
	var count int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM phone_push_bells WHERE profile_id = ? AND device_id = 'phone-a' AND session_id = 'sess-keep'`, defaultProfileID).Scan(&count); err != nil || count != 0 {
		t.Fatalf("expired bell row count = %d, %v; want 0", count, err)
	}

	if err := s.SetPhonePushBell(PhonePushBell{ProfileID: defaultProfileID, DeviceID: "phone-a", SessionID: "sess-keep", Level: PhonePushLevelAll}); err != nil {
		t.Fatal(err)
	}
	allMap, err := s.LiveAllPhonesSessionBells(base)
	if err != nil {
		t.Fatal(err)
	}
	if len(allMap) != 4 || allMap["sess-keep"].Level != PhonePushLevelAttention || allMap["sess-work"].Level != PhonePushLevelAttention {
		t.Fatalf("LiveAllPhonesSessionBells = %+v", allMap)
	}

	if removed, err := s.RemovePhonePairing("phone-a", defaultProfileID); err != nil || !removed {
		t.Fatalf("RemovePhonePairing = %v, %v", removed, err)
	}
	keepBells, err = s.LiveSessionPhonePushBells(defaultProfileID, "sess-keep", base)
	if err != nil {
		t.Fatal(err)
	}
	wantDevices := []string{"", "phone-b"}
	gotDevices := []string{}
	for _, b := range keepBells {
		gotDevices = append(gotDevices, b.DeviceID)
	}
	if !slices.Equal(gotDevices, wantDevices) {
		t.Fatalf("after removing phone-a from default profile, devices = %v, want %v", gotDevices, wantDevices)
	}
	workBells, err := s.LivePhonePushBells(workProfile.ID, base)
	if err != nil || len(workBells) != 2 {
		t.Fatalf("removing phone-a from default profile touched work bells: %+v, %v", workBells, err)
	}

	if _, err := s.CloseSession("sess-close", SessionClose{}, base); err != nil {
		t.Fatal(err)
	}
	if closedBells, err := s.LiveSessionPhonePushBells(defaultProfileID, "sess-close", base); err != nil || len(closedBells) != 0 {
		t.Fatalf("after CloseSession, bells = %+v, %v; want empty", closedBells, err)
	}

	s.Remove("sess-remove")
	if removedBells, err := s.LiveSessionPhonePushBells(defaultProfileID, "sess-remove", base); err != nil || len(removedBells) != 0 {
		t.Fatalf("after Remove, bells = %+v, %v; want empty", removedBells, err)
	}

	if _, _, err := s.DeleteProfile(workProfile.ID, workProfile.Revision, 0); err != nil {
		t.Fatal(err)
	}
	if workBells, err := s.LivePhonePushBells(workProfile.ID, base); err != nil || len(workBells) != 0 {
		t.Fatalf("after DeleteProfile, work bells = %+v, %v; want empty", workBells, err)
	}

	if cleared, err := s.ClearPhonePushBell(defaultProfileID, "", "sess-keep"); err != nil || !cleared {
		t.Fatalf("ClearPhonePushBell = %v, %v; want true, nil", cleared, err)
	}
	if cleared, err := s.ClearPhonePushBell(defaultProfileID, "", "sess-keep"); err != nil || cleared {
		t.Fatalf("second ClearPhonePushBell = %v, %v; want false, nil", cleared, err)
	}
}
