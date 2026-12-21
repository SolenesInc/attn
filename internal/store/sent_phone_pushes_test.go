package store

import (
	"path/filepath"
	"slices"
	"testing"
	"time"
)

const sentPhonePushesMigration = 1796649133497741

func TestSentPhonePushesMigrationAndLifecycle(t *testing.T) {
	path := filepath.Join(t.TempDir(), "sent-phone-pushes.db")
	db, err := OpenDBAtSchemaVersion(path, sentPhonePushesMigration-1)
	if err != nil {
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
	if err := s.home.db.QueryRow(`SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_sent_phone_pushes_session'`).Scan(&indexName); err != nil {
		t.Fatalf("missing idx_sent_phone_pushes_session after migration: %v", err)
	}

	profiles, err := s.ListProfiles(false)
	if err != nil || len(profiles) == 0 {
		t.Fatalf("ListProfiles = %+v, %v", profiles, err)
	}
	defaultProfile := profiles[0]
	workProfile, _, err := s.CreateProfile("Work")
	if err != nil {
		t.Fatal(err)
	}

	now := time.Now()
	for _, pairing := range []PhonePairing{
		{PhoneID: "phone-a", ProfileID: defaultProfile.ID, PhoneSignPub: []byte("pub-a"), PhoneNoisePub: []byte("noise-a"), Name: "iPhone", CreatedAt: now},
		{PhoneID: "phone-b", ProfileID: defaultProfile.ID, PhoneSignPub: []byte("pub-b"), PhoneNoisePub: []byte("noise-b"), Name: "iPad", CreatedAt: now},
		{PhoneID: "phone-a", ProfileID: workProfile.ID, PhoneSignPub: []byte("pub-a"), PhoneNoisePub: []byte("noise-a"), Name: "iPhone", CreatedAt: now},
	} {
		if err := s.AddPhonePairing(pairing); err != nil {
			t.Fatal(err)
		}
	}

	seedRows := []SentPhonePush{
		{ID: "s:sess-1", ProfileID: defaultProfile.ID, SessionID: "sess-1", PhoneID: "phone-a", SentAtMs: 1000},
		{ID: "s:sess-1", ProfileID: defaultProfile.ID, SessionID: "sess-1", PhoneID: "phone-b", SentAtMs: 1000},
		{ID: "a:ask-1", ProfileID: defaultProfile.ID, SessionID: "sess-1", PhoneID: "phone-a", SentAtMs: 1500},
		{ID: "s:sess-2", ProfileID: workProfile.ID, SessionID: "sess-2", PhoneID: "phone-a", SentAtMs: 2000},
		{ID: "s:stale", ProfileID: defaultProfile.ID, SessionID: "stale", PhoneID: "phone-b", SentAtMs: 500},
	}
	for _, row := range seedRows {
		if err := s.RecordSentPhonePush(row); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.RecordSentPhonePush(SentPhonePush{ID: "s:sess-1", ProfileID: defaultProfile.ID, SessionID: "sess-1", PhoneID: "phone-a", SentAtMs: 1200}); err != nil {
		t.Fatal(err)
	}

	got, err := s.SentPhonePushesForID("s:sess-1")
	if err != nil {
		t.Fatal(err)
	}
	want := []SentPhonePush{
		{ID: "s:sess-1", ProfileID: defaultProfile.ID, SessionID: "sess-1", PhoneID: "phone-a", SentAtMs: 1200},
		{ID: "s:sess-1", ProfileID: defaultProfile.ID, SessionID: "sess-1", PhoneID: "phone-b", SentAtMs: 1000},
	}
	if !slices.Equal(got, want) {
		t.Fatalf("SentPhonePushesForID(s:sess-1) = %+v, want %+v", got, want)
	}

	sessionRows, err := s.SentSessionPhonePushes()
	if err != nil {
		t.Fatal(err)
	}
	for _, row := range sessionRows {
		if row.ID == "a:ask-1" {
			t.Fatalf("SentSessionPhonePushes included ask row %+v", row)
		}
	}
	if len(sessionRows) != 4 {
		t.Fatalf("len(SentSessionPhonePushes) = %d (%+v), want 4", len(sessionRows), sessionRows)
	}

	if err := s.PruneSentPhonePushesBefore(1000); err != nil {
		t.Fatal(err)
	}
	stale, err := s.SentPhonePushesForID("s:stale")
	if err != nil || len(stale) != 0 {
		t.Fatalf("stale row after prune = %+v, %v; want empty", stale, err)
	}

	if removed, err := s.RemovePhonePairing("phone-a", defaultProfile.ID); err != nil || !removed {
		t.Fatalf("RemovePhonePairing = %v, %v", removed, err)
	}
	got, err = s.SentPhonePushesForID("s:sess-1")
	if err != nil {
		t.Fatal(err)
	}
	if wantRemaining := []SentPhonePush{{ID: "s:sess-1", ProfileID: defaultProfile.ID, SessionID: "sess-1", PhoneID: "phone-b", SentAtMs: 1000}}; !slices.Equal(got, wantRemaining) {
		t.Fatalf("after removing phone-a from default profile, s:sess-1 = %+v, want %+v", got, wantRemaining)
	}
	if asks, err := s.SentPhonePushesForID("a:ask-1"); err != nil || len(asks) != 0 {
		t.Fatalf("after removing phone-a, a:ask-1 = %+v, %v; want empty", asks, err)
	}
	if workRows, err := s.SentPhonePushesForID("s:sess-2"); err != nil || len(workRows) != 1 {
		t.Fatalf("removing phone-a from default profile dropped work profile row: %+v, %v", workRows, err)
	}

	if _, _, err := s.DeleteProfile(workProfile.ID, workProfile.Revision, 0); err != nil {
		t.Fatalf("DeleteProfile(work): %v", err)
	}
	if workRows, err := s.SentPhonePushesForID("s:sess-2"); err != nil || len(workRows) != 0 {
		t.Fatalf("after DeleteProfile(work), s:sess-2 = %+v, %v; want empty", workRows, err)
	}

	if err := s.DeleteSentPhonePush("s:sess-1", defaultProfile.ID, "phone-b"); err != nil {
		t.Fatal(err)
	}
	if remaining, err := s.SentPhonePushesForID("s:sess-1"); err != nil || len(remaining) != 0 {
		t.Fatalf("after DeleteSentPhonePush, s:sess-1 = %+v, %v; want empty", remaining, err)
	}
}
