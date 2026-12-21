package store

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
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

func TestProfileStoreBlocksCrossProfileDesktopsAsksAutomationsAndArtifacts(t *testing.T) {
	s, _ := openProfileStore(t)
	home, homeDesk := mustCreateProfile(t, s, "Home")
	side, sideDesk := mustCreateProfile(t, s, "Side")
	now := time.Now().UTC()

	addProfileSession(t, s, "sess-home", home.ID)
	addProfileSession(t, s, "sess-side", side.ID)

	psHome := s.ForProfile(home.ID)
	psSide := s.ForProfile(side.ID)

	if _, err := psHome.GetDesktop(sideDesk.ID); profiles.CodeOf(err) != profiles.CodeCrossProfile {
		t.Fatalf("psHome.GetDesktop(sideDesk) err = %v, want CodeCrossProfile", err)
	}
	if _, err := psHome.RenameDesktop(sideDesk.ID, "Hijack"); profiles.CodeOf(err) != profiles.CodeCrossProfile {
		t.Fatalf("psHome.RenameDesktop(sideDesk) err = %v, want CodeCrossProfile", err)
	}
	if _, err := psHome.GetDesktop(homeDesk.ID); err != nil {
		t.Fatalf("psHome.GetDesktop(homeDesk) err = %v", err)
	}

	if psHome.SetSessionPriority("sess-side", true) {
		t.Fatal("psHome.SetSessionPriority(sess-side) succeeded; want false")
	}
	if psHome.SetSessionContextWindowCap("sess-side", 50000) {
		t.Fatal("psHome.SetSessionContextWindowCap(sess-side) succeeded; want false")
	}
	if err := psHome.SetSessionRouting("sess-side", "local"); profiles.CodeOf(err) != profiles.CodeCrossProfile {
		t.Fatalf("psHome.SetSessionRouting(sess-side) err = %v, want CodeCrossProfile", err)
	}
	if err := psHome.RecordSessionFocus("sess-home", now); err != nil {
		t.Fatalf("RecordSessionFocus(sess-home): %v", err)
	}
	if err := psSide.RecordSessionFocus("sess-side", now); err != nil {
		t.Fatalf("RecordSessionFocus(sess-side): %v", err)
	}
	focusHome, err := psHome.SessionFocusTimes()
	if err != nil {
		t.Fatalf("psHome.SessionFocusTimes: %v", err)
	}
	if _, leaked := focusHome["sess-side"]; leaked {
		t.Fatalf("psHome.SessionFocusTimes leaked sess-side: %+v", focusHome)
	}

	sideAsk := Ask{
		ID: "ask-side", SessionID: "sess-side", To: who.Session("sess-side").Address(),
		Subject: "Side Q", Markdown: "Side body", Host: s.MachineID(), CreatedAt: now.Format(time.RFC3339),
	}
	if err := s.AddAsk(sideAsk, now.Add(time.Hour)); err != nil {
		t.Fatalf("AddAsk: %v", err)
	}
	if _, err := psHome.GetOpenAsk("ask-side"); profiles.CodeOf(err) != profiles.CodeCrossProfile {
		t.Fatalf("psHome.GetOpenAsk(ask-side) err = %v, want CodeCrossProfile", err)
	}
	if _, err := psSide.GetOpenAsk("ask-side"); err != nil {
		t.Fatalf("psSide.GetOpenAsk(ask-side) err = %v", err)
	}

	defSide, err := psSide.UpsertAutomationDefinition(0, "Side Auto", `{"name":"Side Auto"}`, now)
	if err != nil {
		t.Fatalf("psSide.UpsertAutomationDefinition: %v", err)
	}
	if got, err := psHome.GetAutomationDefinition(defSide.ID); err != nil || got != nil {
		t.Fatalf("psHome.GetAutomationDefinition(side) = %+v, %v; want nil, nil", got, err)
	}
	if defs, err := psHome.ListAutomationDefinitions(); err != nil || len(defs) != 0 {
		t.Fatalf("psHome.ListAutomationDefinitions = %+v, %v; want empty", defs, err)
	}
	if _, _, err := psHome.SetAutomationEnabled(defSide.ID, false, now); profiles.CodeOf(err) != profiles.CodeCrossProfile {
		t.Fatalf("psHome.SetAutomationEnabled(side) err = %v, want CodeCrossProfile", err)
	}

	if err := psSide.RecordCommandUsage("cmd.side"); err != nil {
		t.Fatalf("psSide.RecordCommandUsage: %v", err)
	}
	if usage, err := psHome.GetCommandUsage(); err != nil || len(usage) != 0 {
		t.Fatalf("psHome.GetCommandUsage = %+v, %v; want empty", usage, err)
	}

	if err := psSide.SaveAttnDocSidecar("doc:shared", 1, json.RawMessage(`{"side":true}`)); err != nil {
		t.Fatalf("psSide.SaveAttnDocSidecar: %v", err)
	}
	if _, found, err := psHome.AttnDocSidecar("doc:shared"); err != nil || found {
		t.Fatalf("psHome.AttnDocSidecar found=%v err=%v; want false, nil", found, err)
	}

	if err := psSide.SaveAttachment(StoredAttachment{
		ProfileID: side.ID,
		Owner:     protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindAsk, ID: "ask-side"},
		Attachment: protocol.Attachment{
			ID: "att-side", Name: "shot.png", MediaType: "image/png", Bytes: 4,
		},
		State: AttachmentReady,
	}); err != nil {
		t.Fatalf("psSide.SaveAttachment: %v", err)
	}
	if _, err := psHome.Attachment("att-side"); profiles.CodeOf(err) != profiles.CodeCrossProfile {
		t.Fatalf("psHome.Attachment(att-side) err = %v, want CodeCrossProfile", err)
	}
	if got, err := psSide.Attachment("att-side"); err != nil || got == nil || got.Attachment.ID != "att-side" {
		t.Fatalf("psSide.Attachment(att-side) = %+v, %v", got, err)
	}

	if err := s.BeginSavingCheckout(SavedCheckout{
		Generation: "gen-side", MainRepo: "/tmp/repo", Path: "/tmp/repo--side",
		Branch: "feat-side", Owner: side.ID, Ref: "refs/attn/saved/gen-side", Phase: SavedCheckoutSaved,
	}, now); err != nil {
		t.Fatalf("BeginSavingCheckout: %v", err)
	}
	if rows, err := psHome.SavedCheckouts("/tmp/repo"); err != nil || len(rows) != 0 {
		t.Fatalf("psHome.SavedCheckouts = %+v, %v; want empty", rows, err)
	}
	if rows, err := psSide.SavedCheckouts("/tmp/repo"); err != nil || len(rows) != 1 {
		t.Fatalf("psSide.SavedCheckouts = %+v, %v; want 1", rows, err)
	}
}
