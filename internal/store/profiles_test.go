package store

import (
	"errors"
	"path/filepath"
	"reflect"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

func openProfileStore(t *testing.T) (*Store, func() *Store) {
	t.Helper()
	dbPath := filepath.Join(t.TempDir(), "attn.db")
	s, err := NewWithDB(dbPath)
	if err != nil {
		t.Fatalf("NewWithDB: %v", err)
	}
	current := s
	t.Cleanup(func() { current.Close() })
	restart := func() *Store {
		t.Helper()
		if err := current.Close(); err != nil {
			t.Fatalf("closing store before restart: %v", err)
		}
		reopened, err := NewWithDB(dbPath)
		if err != nil {
			t.Fatalf("reopening store: %v", err)
		}
		current = reopened
		return reopened
	}
	return s, restart
}

func addProfileSession(t *testing.T, s *Store, id, profileID string) {
	t.Helper()
	now := string(protocol.TimestampNow())
	if err := s.AddChecked(&protocol.Session{
		ID: protocol.SessionID(id), Label: id, Agent: "codex", Directory: "/tmp/project", ProfileID: profileID,
		State: protocol.SessionStateIdle, StateSince: now, StateUpdatedAt: now, LastSeen: now,
	}, id); err != nil {
		t.Fatalf("adding session %s: %v", id, err)
	}
}

func mustPlace(t *testing.T, s *Store, desktopID, sessionID string) (profiles.Desktop, string) {
	t.Helper()
	placed, paneID, err := s.PlaceSession(SessionPlacementRequest{
		DesktopID: desktopID, SessionID: protocol.SessionID(sessionID),
		Direction: layouttree.DirectionVertical, Title: sessionID,
	})
	if err != nil {
		t.Fatalf("PlaceSession(%s on %s): %v", sessionID, desktopID, err)
	}
	return placed, paneID
}

func wantCode(t *testing.T, err error, code profiles.Code) *profiles.Error {
	t.Helper()
	var profileErr *profiles.Error
	if !errors.As(err, &profileErr) {
		t.Fatalf("error = %v, want a profiles error with code %s", err, code)
	}
	if profileErr.Code != code {
		t.Fatalf("error code = %s (%s), want %s", profileErr.Code, profileErr.Message, code)
	}
	return profileErr
}

func TestCorruptArrangementsAreRefusedNotNormalized(t *testing.T) {
	s, _ := openProfileStore(t)
	profile, desktop := mustCreateProfile(t, s, "Main")
	addProfileSession(t, s, "agent-a", profile.ID)
	placed, paneA := mustPlace(t, s, desktop.ID, "agent-a")

	cases := []struct {
		name    string
		corrupt func(profiles.Desktop) profiles.Desktop
	}{
		{"leaf without a pane row", func(d profiles.Desktop) profiles.Desktop {
			d.Tree, _ = layouttree.Split(d.Tree, paneA, "pane-orphan", "split-1", layouttree.DirectionVertical, 0.5)
			return d
		}},
		{"pane row without a leaf", func(d profiles.Desktop) profiles.Desktop {
			d.Panes = append(d.Panes, profiles.Pane{PaneID: "pane-extra", Kind: profiles.PaneKindAgent, SessionID: "agent-a", Status: profiles.PaneStatusReady})
			return d
		}},
		{"ratio outside the open interval", func(d profiles.Desktop) profiles.Desktop {
			d.Tree = layouttree.Node{Type: "split", SplitID: "split-1", Direction: layouttree.DirectionVertical, Ratio: 1.5, Children: []layouttree.Node{d.Tree, {Type: "tile", TileID: "tile-1", TileKind: "markdown"}}}
			return d
		}},
		{"split with one child", func(d profiles.Desktop) profiles.Desktop {
			d.Tree = layouttree.Node{Type: "split", SplitID: "split-1", Direction: layouttree.DirectionVertical, Ratio: 0.5, Children: []layouttree.Node{d.Tree}}
			return d
		}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := s.EditDesktopArrangement(desktop.ID, func(d profiles.Desktop) (profiles.Desktop, error) {
				return tc.corrupt(d), nil
			})
			wantCode(t, err, profiles.CodeInvalid)
			got, _ := s.GetDesktop(desktop.ID)
			if !reflect.DeepEqual(got, placed) {
				t.Fatalf("a refused write changed the desktop:\n got: %+v\nwant: %+v", got, placed)
			}
		})
	}
}

func TestReAddingASessionNeverChangesItsProfile(t *testing.T) {
	s, _ := openProfileStore(t)
	home, _ := mustCreateProfile(t, s, "Home")
	work, _ := mustCreateProfile(t, s, "Work")
	addProfileSession(t, s, "agent", home.ID)

	session := s.Get("agent")
	session.ProfileID = work.ID
	if err := s.AddChecked(session, ""); err != nil {
		t.Fatal(err)
	}
	session.ProfileID = ""
	if err := s.AddChecked(session, ""); err != nil {
		t.Fatal(err)
	}
	if got := s.Get("agent").ProfileID; got != home.ID {
		t.Fatalf("profile after re-adds = %q, want %s: membership changes only through a move", got, home.ID)
	}
}

func TestDeletingAProfileRemovesItsViewsAndFollowedViewsExcludesSoftDeletedProfiles(t *testing.T) {
	s, restart := openProfileStore(t)
	home, _ := mustCreateProfile(t, s, "Home")
	side, _ := mustCreateProfile(t, s, "Side")

	now := time.Now().UTC()
	files := map[string][]byte{"view.md": []byte("# Lookout\n")}
	if err := s.KeepView(home.ID, "keep-home", "", ViewVersion{SavedAt: now}, files); err != nil {
		t.Fatal(err)
	}
	if err := s.SetViewFollows(home.ID, "keep-home", "/tmp/home-folder"); err != nil {
		t.Fatal(err)
	}
	if err := s.KeepView(side.ID, "lookout", "", ViewVersion{SavedAt: now}, files); err != nil {
		t.Fatal(err)
	}
	if err := s.SetViewFollows(side.ID, "lookout", "/tmp/side-folder"); err != nil {
		t.Fatal(err)
	}
	if err := s.SetViewFolder(side.ID, "lookout", "self", "/tmp/placed/lookout", 1); err != nil {
		t.Fatal(err)
	}
	viewPath := HostPath{Host: "self", Path: "/tmp/placed/lookout/view.md"}
	if err := s.SaveViewAnswer(side.ID, viewPath, protocol.ViewAnswer{Row: protocol.Ptr("r1"), Part: protocol.Ptr("p1"), Text: protocol.Ptr("yes")}); err != nil {
		t.Fatal(err)
	}
	if err := s.RecordViewSent(side.ID, viewPath, protocol.ViewSent{At: now.Format(time.RFC3339Nano), Responses: "[]", Told: true}); err != nil {
		t.Fatal(err)
	}
	if err := s.StartViewCommands(side.ID, viewPath.Path, "self", []StartedViewCommand{{Line: "echo ok", ScriptSHA256: "abc"}}, now); err != nil {
		t.Fatal(err)
	}

	if _, _, err := s.DeleteProfile(side.ID, side.Revision, 0); err != nil {
		t.Fatalf("DeleteProfile: %v", err)
	}
	s = restart()

	followed, err := s.FollowedViews()
	if err != nil {
		t.Fatal(err)
	}
	if len(followed) != 1 || followed[0].ProfileID != home.ID || followed[0].Name != "keep-home" {
		t.Fatalf("FollowedViews after delete + restart = %+v, want only home's keep-home", followed)
	}
	for _, table := range []string{"views", "view_versions", "view_files", "view_started", "view_drafts", "view_sends"} {
		var count int
		if err := s.db.QueryRow(`SELECT COUNT(*) FROM `+table+` WHERE profile_id = ?`, side.ID).Scan(&count); err != nil {
			t.Fatalf("count %s: %v", table, err)
		}
		if count != 0 {
			t.Errorf("%s still has %d rows for deleted profile %s", table, count, side.ID)
		}
	}

	if _, err := s.db.Exec(`INSERT INTO views (profile_id, name, version, machine_id, follows) VALUES (?, 'stale', 1, '', '/tmp/legacy-folder')`, side.ID); err != nil {
		t.Fatal(err)
	}
	followed, err = s.FollowedViews()
	if err != nil {
		t.Fatal(err)
	}
	if len(followed) != 1 || followed[0].ProfileID != home.ID {
		t.Fatalf("FollowedViews with stale row on soft-deleted profile = %+v, want only home's view", followed)
	}
}
