package store

import (
	"errors"
	"path/filepath"
	"reflect"
	"sort"
	"strings"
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
	}); err != nil {
		t.Fatalf("adding session %s: %v", id, err)
	}
}

func mustCreateProfile(t *testing.T, s *Store, name string) (profiles.Profile, profiles.Desktop) {
	t.Helper()
	profile, desktop, err := s.CreateProfile(name)
	if err != nil {
		t.Fatalf("CreateProfile(%q): %v", name, err)
	}
	return profile, desktop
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

func TestProfileIDsSurviveRenameAndDeletedNamesAreReusable(t *testing.T) {
	s, restart := openProfileStore(t)
	work, _ := mustCreateProfile(t, s, "Work")
	home, _ := mustCreateProfile(t, s, "Home")
	converted, err := s.MostRecentlyUsedProfile()
	if err != nil || converted.Name != DefaultProfileName {
		t.Fatalf("converted profile = %+v, %v; want %s", converted, err, DefaultProfileName)
	}
	if _, _, err := s.DeleteProfile(converted.ID, converted.Revision, 0); err != nil {
		t.Fatalf("deleting the converted Default profile: %v", err)
	}
	addProfileSession(t, s, "live-agent", work.ID)
	addProfileSession(t, s, "closed-agent", work.ID)
	if _, err := s.CloseSession("closed-agent", SessionClose{}, time.Now()); err != nil {
		t.Fatalf("closing closed-agent: %v", err)
	}

	_, _, err = s.CreateProfile("  Home ")
	wantCode(t, err, profiles.CodeNameTaken)
	_, err = s.RenameProfile(work.ID, "Home", work.Revision)
	wantCode(t, err, profiles.CodeNameTaken)
	_, _, err = s.CreateProfile("home")
	wantCode(t, err, profiles.CodeNameTaken)
	if err == nil || !strings.Contains(err.Error(), `"Home"`) {
		t.Errorf("creating \"home\" beside \"Home\" = %v, want a refusal naming the existing profile", err)
	}
	_, err = s.RenameProfile(work.ID, "HOME", work.Revision)
	wantCode(t, err, profiles.CodeNameTaken)

	renamed, err := s.RenameProfile(work.ID, "Office", work.Revision)
	if err != nil {
		t.Fatalf("RenameProfile: %v", err)
	}
	if renamed.ID != work.ID || renamed.Revision != work.Revision+1 {
		t.Fatalf("renamed profile = %+v, want the same id at the next revision", renamed)
	}
	if profileID, _ := s.SessionProfileID("live-agent"); profileID != work.ID {
		t.Fatalf("live-agent profile after rename = %s, want %s", profileID, work.ID)
	}

	if _, _, err := s.DeleteProfile(work.ID, renamed.Revision, 0); err == nil {
		t.Fatal("deleted a profile with a live agent")
	}
	if _, err := s.CloseSession("live-agent", SessionClose{}, time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.DeleteProfile(work.ID, renamed.Revision, 0); err != nil {
		t.Fatal(err)
	}
	if profileID, _ := s.SessionProfileID("closed-agent"); profileID != work.ID {
		t.Fatalf("closed-agent profile = %s, want its history kept at %s", profileID, work.ID)
	}
	_, _, err = s.DeleteProfile(home.ID, home.Revision, 0)
	wantCode(t, err, profiles.CodeLastProfile)

	s = restart()
	reborn, _, err := s.CreateProfile("Office")
	if err != nil {
		t.Fatalf("reusing a deleted profile's name: %v", err)
	}
	if reborn.ID == work.ID {
		t.Fatalf("profile id %s was reused for a new profile", work.ID)
	}
	tombstone, err := s.GetProfile(work.ID)
	if err != nil || !tombstone.Deleted() {
		t.Fatalf("deleted profile = %+v, %v; want it kept as history", tombstone, err)
	}
	live, _ := s.ListProfiles(false)
	var names []string
	for _, profile := range live {
		names = append(names, profile.Name)
	}
	sort.Strings(names)
	if !reflect.DeepEqual(names, []string{"Home", "Office"}) {
		t.Fatalf("live profiles = %v, want Home and the new Office", names)
	}
	_, err = s.RenameProfile(work.ID, "Back", tombstone.Revision)
	wantCode(t, err, profiles.CodeProfileDeleted)
}

func TestReAddingASessionNeverChangesItsProfile(t *testing.T) {
	s, _ := openProfileStore(t)
	home, _ := mustCreateProfile(t, s, "Home")
	work, _ := mustCreateProfile(t, s, "Work")
	addProfileSession(t, s, "agent", home.ID)

	session := s.Get("agent")
	session.ProfileID = work.ID
	if err := s.AddChecked(session); err != nil {
		t.Fatal(err)
	}
	session.ProfileID = ""
	if err := s.AddChecked(session); err != nil {
		t.Fatal(err)
	}
	if got := s.Get("agent").ProfileID; got != home.ID {
		t.Fatalf("profile after re-adds = %q, want %s: membership changes only through a move", got, home.ID)
	}
}

func TestMoveBetweenDesktopsCommitsSourceAndTargetTogether(t *testing.T) {
	s, restart := openProfileStore(t)
	profile, first := mustCreateProfile(t, s, "Main")

	for _, id := range []string{"agent-a", "agent-b", "agent-c"} {
		addProfileSession(t, s, id, profile.ID)
	}
	mustPlace(t, s, first.ID, "agent-a")
	source, paneB := mustPlace(t, s, first.ID, "agent-b")
	_, second, err := s.CreateDesktop(profile.ID, "", 0, true)
	if err != nil {
		t.Fatalf("CreateDesktop: %v", err)
	}
	target, paneC := mustPlace(t, s, second.ID, "agent-c")

	_, err = s.MoveLeaf(LeafMoveRequest{
		SourceDesktopID: first.ID, TargetDesktopID: second.ID, LeafID: paneB, AnchorID: "pane-that-is-not-there",
		Direction: layouttree.DirectionHorizontal,
	})
	wantCode(t, err, profiles.CodeNotFound)
	for _, want := range []profiles.Desktop{source, target} {
		got, _ := s.GetDesktop(want.ID)
		if !reflect.DeepEqual(got, want) {
			t.Fatalf("a refused move changed desktop %s:\n got: %+v\nwant: %+v", want.ID, got, want)
		}
	}

	moved, err := s.MoveLeaf(LeafMoveRequest{
		SourceDesktopID: first.ID, TargetDesktopID: second.ID, LeafID: paneB, AnchorID: paneC,
		Direction: layouttree.DirectionHorizontal, LeafShare: 0.25,
		Activate: true,
	})
	if err != nil {
		t.Fatalf("MoveLeaf: %v", err)
	}
	if moved.FinalLeafID != paneB {
		t.Fatalf("pane id changed from %s to %s across the move", paneB, moved.FinalLeafID)
	}
	if moved.Source.Revision != source.Revision+1 || moved.Target.Revision != target.Revision+1 {
		t.Fatalf("revisions after move = %d and %d, want both bumped once", moved.Source.Revision, moved.Target.Revision)
	}

	s = restart()
	placement, found, err := s.SessionPlacement("agent-b")
	if err != nil || !found || placement.DesktopID != second.ID || placement.PaneID != paneB {
		t.Fatalf("agent-b placement after restart = %+v found=%v err=%v, want pane %s on %s", placement, found, err, paneB, second.ID)
	}
	gotTarget, _ := s.GetDesktop(second.ID)
	if gotTarget.ActivePaneID != paneB {
		t.Fatalf("target active pane = %s, want the moved pane %s", gotTarget.ActivePaneID, paneB)
	}
	if gotTarget.Tree.Ratio != 0.75 || !gotTarget.Tree.RatioLocked {
		t.Fatalf("target split = ratio %v locked %v, want the dropped leaf to keep its 0.25 share", gotTarget.Tree.Ratio, gotTarget.Tree.RatioLocked)
	}
	gotSource, _ := s.GetDesktop(first.ID)
	if ids := layouttree.PaneIDs(gotSource.Tree); len(ids) != 1 || gotSource.ActivePaneID != ids[0] {
		t.Fatalf("source after move = panes %v active %q, want its one remaining pane active", ids, gotSource.ActivePaneID)
	}
	if session := s.Get("agent-b"); session == nil || session.ID != "agent-b" {
		t.Fatalf("session identity changed across the move: %+v", session)
	}
	assertStoredDesktopsHoldTheirInvariants(t, s, profile.ID)
}

func TestALaunchedSessionLandsBesideTheActivePaneOfTheCurrentDesktop(t *testing.T) {
	s, _ := openProfileStore(t)
	profile, desktop := mustCreateProfile(t, s, "Work")
	addProfileSession(t, s, "first", profile.ID)
	addProfileSession(t, s, "second", profile.ID)
	addProfileSession(t, s, "third", profile.ID)

	placed, firstPane, err := s.PlaceLaunchedSession(SessionPlacementRequest{SessionID: "first", Status: profiles.PaneStatusReady})
	if err != nil || placed.ID != desktop.ID {
		t.Fatalf("first launch placed on %s err=%v, want the current desktop %s", placed.ID, err, desktop.ID)
	}
	placed, secondPane, err := s.PlaceLaunchedSession(SessionPlacementRequest{SessionID: "second", Status: profiles.PaneStatusReady, Focus: true})
	if err != nil || placed.ActivePaneID != secondPane {
		t.Fatalf("second launch = %+v err=%v, want the user's launch focused", placed, err)
	}
	placed, _, err = s.PlaceLaunchedSession(SessionPlacementRequest{DesktopID: desktop.ID, SessionID: "third", AnchorPaneID: firstPane, Status: profiles.PaneStatusReady})
	if err != nil {
		t.Fatal(err)
	}
	if placed.ActivePaneID != secondPane {
		t.Fatalf("active pane after an unfocused launch = %s, want %s kept: an agent never takes the user's focus by appearing", placed.ActivePaneID, secondPane)
	}
	if got := layouttree.PaneIDs(placed.Tree); len(got) != 3 || got[0] != firstPane {
		t.Fatalf("panes = %v, want the third split beside the first", got)
	}
	assertStoredDesktopsHoldTheirInvariants(t, s, profile.ID)
}

func assertStoredDesktopsHoldTheirInvariants(t *testing.T, s *Store, profileID string) {
	t.Helper()
	profile, desktops, err := s.ProfileArrangement(profileID)
	if err != nil {
		t.Fatalf("ProfileArrangement(%s): %v", profileID, err)
	}
	current := false
	sessions := make(map[string]string)
	for _, desktop := range desktops {
		if err := profiles.CheckDesktop(desktop); err != nil {
			t.Fatalf("stored desktop broke an invariant: %v", err)
		}
		current = current || desktop.ID == profile.CurrentDesktopID
		for _, pane := range desktop.Panes {
			if other, dup := sessions[string(pane.SessionID)]; dup {
				t.Fatalf("session %s is placed on desktops %s and %s", pane.SessionID, other, desktop.ID)
			}
			sessions[string(pane.SessionID)] = desktop.ID
		}
	}
	if !profile.Deleted() && !current {
		t.Fatalf("profile %s names current desktop %q, which is not one of its desktops", profile.ID, profile.CurrentDesktopID)
	}
}
