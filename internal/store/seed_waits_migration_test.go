package store

import (
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

func TestAnUpgradeTurnsEveryStandbyAndReminderIntoAWaitWithADeadline(t *testing.T) {
	const newestMigrationWithStandbyAndReminders = 1795951536368738
	path := filepath.Join(t.TempDir(), "attn.db")
	older, err := newStoreAtVersion(path, newestMigrationWithStandbyAndReminders)
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now().UTC().Truncate(time.Second)
	if _, err := older.DefineDocumentCollection(garden.SeedsSchema(), now); err != nil {
		t.Fatal(err)
	}
	schema, _, err := older.DocumentCollection(garden.Namespace, garden.CollectionSeeds)
	if err != nil {
		t.Fatal(err)
	}
	profile, err := older.ProfileMigration()
	if err != nil {
		t.Fatal(err)
	}
	profileID := profile.Manifest.ProfileID
	tender := who.Session("tender-of-reminder-alone")
	seed, err := garden.Seed{ID: "s-remind", ProfileID: profileID, Title: "reminder alone", Status: garden.StatusGrowing, Tender: tender}.Encode()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := older.PutDocument(*schema, "s-remind", seed, now, nil); err != nil {
		t.Fatal(err)
	}
	setBy := who.Session("setter").Actor()
	remindAt := now.Add(3 * time.Hour)
	bothAt := now.Add(6 * time.Hour)
	standby := func(seedID, note string) {
		t.Helper()
		if _, err := older.home.db.Exec(`INSERT INTO seed_standby (seed_id, profile_id, tender, note, set_at, set_by) VALUES (?, ?, ?, ?, ?, ?)`,
			seedID, profileID, who.Session(protocol.SessionID("tender-of-"+seedID)), note, now.Format(time.RFC3339Nano), setBy); err != nil {
			t.Fatal(err)
		}
	}
	reminder := func(seedID, message string, at time.Time) {
		t.Helper()
		stored := `{"at":"` + at.Format(time.RFC3339) + `","message":"` + message + `","set_at":"` + now.Format(time.RFC3339Nano) + `","set_by":"` + setBy.String() + `"}`
		if _, err := older.home.db.Exec(`INSERT INTO seed_reminders (seed_id, remind_at, reminder) VALUES (?, ?, ?)`, seedID, at.Unix(), stored); err != nil {
			t.Fatal(err)
		}
	}
	standby("s-both", "Land it once CI is green")
	reminder("s-both", "Land it once CI is green", bothAt)
	standby("s-alone", "Repeat on Nov 21 and 22")
	reminder("s-remind", "Check the rollout", remindAt)
	tenderResume := map[string]string{profileID: "watches", "profile-any": "any", "profile-off": "off"}
	for id, value := range tenderResume {
		if id != profileID {
			if _, err := older.home.db.Exec(`INSERT INTO profiles (id, name, created_at) VALUES (?, ?, ?)`, id, id, now.Format(time.RFC3339Nano)); err != nil {
				t.Fatal(err)
			}
		}
		if _, err := older.home.db.Exec(`INSERT INTO profile_settings (profile_id, key, value) VALUES (?, 'garden.tender_resume', ?)`, id, value); err != nil {
			t.Fatal(err)
		}
	}
	if err := older.Close(); err != nil {
		t.Fatal(err)
	}

	before := time.Now()
	upgraded, _, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer upgraded.Close()
	waits, err := upgraded.SeedWaits(time.Time{})
	if err != nil {
		t.Fatal(err)
	}
	if len(waits) != 3 {
		t.Fatalf("the upgrade made %d waits, want one for each of the 3 seeds: %+v", len(waits), waits)
	}
	for seedID, wait := range waits {
		if !wait.Open() || wait.ProfileID != profileID || wait.SetBy != setBy || !wait.SetAt.Equal(now) {
			t.Errorf("%s's wait = %+v; want it open, in its profile, set by whoever set the standby or reminder, when they set it", seedID, wait)
		}
	}
	if both := waits["s-both"]; both.Note != "Land it once CI is green" || !both.Deadline.Equal(bothAt) || both.Tender != who.Session("tender-of-s-both") {
		t.Errorf("a standby with a reminder became %+v; want the standby's note and tender with the reminder's time as its deadline", both)
	}
	if remind := waits["s-remind"]; remind.Note != "Check the rollout" || !remind.Deadline.Equal(remindAt) || remind.Tender != tender {
		t.Errorf("a reminder alone became %+v; want its message as the note, its time as the deadline and the seed's tender", remind)
	}
	alone := waits["s-alone"]
	if !strings.HasPrefix(alone.Note, "Repeat on Nov 21 and 22") || !strings.Contains(alone.Note, "give it a deadline") || alone.Tender != who.Session("tender-of-s-alone") {
		t.Errorf("a standby alone became %+v; want its note with a line asking for a deadline next time", alone)
	}
	due, err := upgraded.DueSeedWaits(before.Add(time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	if len(due) != 1 || due[0] != "s-alone" {
		t.Errorf("waits due right after the upgrade = %v; want only the standby that had no time", due)
	}
	for id, want := range map[string]string{profileID: "on", "profile-any": "on", "profile-off": "off"} {
		if got := upgraded.ProfileSetting(id, "garden.tender_resume"); got != want {
			t.Errorf("garden.tender_resume of %s = %q after the upgrade from %q; want %q: any and watches resumed a waiting tender, off never did", id, got, tenderResume[id], want)
		}
	}
	for _, table := range []string{"seed_standby", "seed_reminders"} {
		var n int
		if err := upgraded.home.db.QueryRow(`SELECT COUNT(*) FROM sqlite_master WHERE name = ?`, table).Scan(&n); err != nil || n != 0 {
			t.Errorf("table %s is still there after the upgrade (%d, %v)", table, n, err)
		}
	}
}
