package store

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

func TestProfileStoreIsolatesReadsWritesAndRejectsEmptyProfile(t *testing.T) {
	s, _ := openProfileStore(t)
	home, _ := mustCreateProfile(t, s, "Home")
	side, _ := mustCreateProfile(t, s, "Side")
	selfID := s.MachineID()
	now := time.Now().UTC()

	addProfileSession(t, s, "sess-home", home.ID)
	addProfileSession(t, s, "sess-side", side.ID)

	psHome := s.ForProfile(home.ID)
	psSide := s.ForProfile(side.ID)
	psEmpty := s.ForProfile("")

	if got := psHome.ListSessions(""); len(got) != 1 || got[0].ID != "sess-home" {
		t.Fatalf("psHome.ListSessions = %+v, want only sess-home", got)
	}
	if got := psHome.GetSession("sess-side"); got != nil {
		t.Fatalf("psHome.GetSession(sess-side) = %+v, want nil", got)
	}
	if got := psEmpty.ListSessions(""); len(got) != 0 {
		t.Fatalf("psEmpty.ListSessions = %+v, want empty", got)
	}
	if _, err := psEmpty.SessionLedger(SessionLedgerQuery{}); !errors.Is(err, ErrProfileRequired) {
		t.Fatalf("psEmpty.SessionLedger err = %v, want ErrProfileRequired", err)
	}

	sharedFile := "/tmp/shared-readme.md"
	psHome.RecordFileActivity(FileActivity{Host: selfID, Path: sharedFile, Source: FileActivitySourceOpened, SessionID: "sess-home", At: now})
	psSide.RecordFileActivity(FileActivity{Host: selfID, Path: sharedFile, Source: FileActivitySourceOpened, SessionID: "sess-side", At: now})
	psEmpty.RecordFileActivity(FileActivity{Host: selfID, Path: "/tmp/ignored.md", Source: FileActivitySourceOpened, At: now})

	if got := s.GetRecentFiles(""); len(got) != 0 {
		t.Fatalf("GetRecentFiles(\"\") = %+v, want empty (no unscoped fallback)", got)
	}
	if got := psEmpty.GetRecentFiles(); len(got) != 0 {
		t.Fatalf("psEmpty.GetRecentFiles() = %+v, want empty", got)
	}

	psHome.DeleteFileActivity(selfID, sharedFile)
	if got := psHome.GetRecentFiles(); len(got) != 0 {
		t.Fatalf("psHome.GetRecentFiles after delete = %+v, want empty", got)
	}
	if got := psSide.GetRecentFiles(); len(got) != 1 || got[0].Path != sharedFile {
		t.Fatalf("deleting Home's file_activity affected Side: %+v", got)
	}

	homeDir := filepath.Join(t.TempDir(), "home-project")
	sideDir := filepath.Join(t.TempDir(), "side-project")
	for _, dir := range []string{homeDir, sideDir} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	psHome.UpsertRecentLocation(selfID, homeDir, "")
	psSide.UpsertRecentLocation(selfID, sideDir, "")
	psEmpty.UpsertRecentLocation(selfID, homeDir, "")

	if got := s.GetRecentLocations("", 20, false); len(got) != 0 {
		t.Fatalf("GetRecentLocations(\"\") = %+v, want empty", got)
	}
	if got := psHome.GetRecentLocations(20, false); len(got) != 1 || got[0].Path != resolveRecentLocationPath(homeDir) {
		t.Fatalf("psHome.GetRecentLocations = %+v, want only %s", got, homeDir)
	}
	if got := psSide.GetRecentLocations(20, false); len(got) != 1 || got[0].Path != resolveRecentLocationPath(sideDir) {
		t.Fatalf("psSide.GetRecentLocations = %+v, want only %s", got, sideDir)
	}
	if got := s.GetAllRecentLocations(20, false); len(got) != 2 {
		t.Fatalf("GetAllRecentLocations = %+v, want both profiles' locations for machine repo ranking", got)
	}

	if err := s.AddPhonePairing(PhonePairing{
		PhoneID: "phone-home", ProfileID: home.ID, PhoneSignPub: []byte{1}, PhoneNoisePub: []byte{2},
		Name: "Home Phone", CreatedAt: now, LastSeenAt: now, PushDefault: PhonePushLevelAll,
	}); err != nil {
		t.Fatal(err)
	}
	if err := s.AddPhonePairing(PhonePairing{
		PhoneID: "phone-side", ProfileID: side.ID, PhoneSignPub: []byte{3}, PhoneNoisePub: []byte{4},
		Name: "Side Phone", CreatedAt: now, LastSeenAt: now, PushDefault: PhonePushLevelAll,
	}); err != nil {
		t.Fatal(err)
	}
	if got, err := psHome.ActivePhonePairings(now); err != nil || len(got) != 1 || got[0].PhoneID != "phone-home" {
		t.Fatalf("psHome.ActivePhonePairings = %+v, %v; want only phone-home", got, err)
	}
	if _, err := psEmpty.ActivePhonePairings(now); !errors.Is(err, ErrProfileRequired) {
		t.Fatalf("psEmpty.ActivePhonePairings err = %v, want ErrProfileRequired", err)
	}

	if _, err := psEmpty.AddModelCall("", protocol.ModelCall{}); !errors.Is(err, ErrProfileRequired) {
		t.Fatalf("psEmpty.AddModelCall err = %v, want ErrProfileRequired", err)
	}
	if _, err := psEmpty.Bots(); !errors.Is(err, ErrProfileRequired) {
		t.Fatalf("psEmpty.Bots err = %v, want ErrProfileRequired", err)
	}
	if _, err := psEmpty.ListNotifications(); !errors.Is(err, ErrProfileRequired) {
		t.Fatalf("psEmpty.ListNotifications err = %v, want ErrProfileRequired", err)
	}
	if _, err := psEmpty.PairedSenders(); !errors.Is(err, ErrProfileRequired) {
		t.Fatalf("psEmpty.PairedSenders err = %v, want ErrProfileRequired", err)
	}
}
