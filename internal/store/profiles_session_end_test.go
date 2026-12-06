package store

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
)

func placedPair(t *testing.T) (*Store, profiles.Profile, profiles.Desktop, string, string) {
	t.Helper()
	s, _ := openProfileStore(t)
	profile, desktop := mustCreateProfile(t, s, "attn")
	addProfileSession(t, s, "agent-a", profile.ID)
	addProfileSession(t, s, "agent-b", profile.ID)
	_, paneA := mustPlace(t, s, desktop.ID, "agent-a")
	_, paneB := mustPlace(t, s, desktop.ID, "agent-b")
	return s, profile, desktop, paneA, paneB
}

func wantOnlyPane(t *testing.T, s *Store, desktopID, paneID string) profiles.Desktop {
	t.Helper()
	desktop, err := s.GetDesktop(desktopID)
	if err != nil {
		t.Fatalf("GetDesktop: %v", err)
	}
	if len(desktop.Panes) != 1 || desktop.Panes[0].PaneID != paneID || desktop.ActivePaneID != paneID {
		t.Fatalf("desktop holds panes %+v with active %q, want only %s and active", desktop.Panes, desktop.ActivePaneID, paneID)
	}
	if got := layouttree.PaneIDs(desktop.Tree); len(got) != 1 || got[0] != paneID {
		t.Fatalf("desktop tree holds panes %v, want only %s", got, paneID)
	}
	return desktop
}

func TestAPaneWhoseSessionVanishedNeverBlocksItsDesktop(t *testing.T) {
	s, profile, desktop, paneA, paneB := placedPair(t)
	for _, id := range []string{"agent-a", "agent-b"} {
		if _, err := s.db.Exec(`UPDATE sessions SET closed_at = '2026-01-01T00:00:00Z' WHERE id = ?`, id); err != nil {
			t.Fatal(err)
		}
	}
	current, err := s.GetDesktop(desktop.ID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.SetDesktopSplitRatio(desktop.ID, current.Tree.SplitID, 0.3); err != nil {
		t.Fatalf("a desktop holding closed agents refused a ratio change: %v", err)
	}
	if _, err := s.RemoveSessionPlacement("agent-a"); err != nil {
		t.Fatalf("removing closed agent-a while agent-b is also closed: %v", err)
	}
	wantOnlyPane(t, s, desktop.ID, paneB)

	if _, err := s.db.Exec(`DELETE FROM sessions WHERE id = 'agent-b'`); err != nil {
		t.Fatal(err)
	}
	addProfileSession(t, s, "agent-c", profile.ID)
	mustPlace(t, s, desktop.ID, "agent-c")
	current, err = s.GetDesktop(desktop.ID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.RemoveLeaf(desktop.ID, paneB); err != nil {
		t.Fatalf("removing the pane of a session that no longer exists: %v", err)
	}
	_ = paneA

	addProfileSession(t, s, "agent-d", profile.ID)
	if _, err := s.CloseSession("agent-d", SessionClose{}, time.Now()); err != nil {
		t.Fatal(err)
	}
	current, _ = s.GetDesktop(desktop.ID)
	_, _, err = s.PlaceSession(SessionPlacementRequest{DesktopID: desktop.ID, SessionID: "agent-d"})
	wantCode(t, err, profiles.CodeSessionClosed)
}

func TestAMoveWhoseTargetWriteFailsLeavesTheSourceUntouched(t *testing.T) {
	s, _ := openProfileStore(t)
	profile, source := mustCreateProfile(t, s, "attn")

	addProfileSession(t, s, "agent-a", profile.ID)
	addProfileSession(t, s, "agent-b", profile.ID)
	source, paneA := mustPlace(t, s, source.ID, "agent-a")
	_, target, err := s.CreateDesktop(profile.ID, "", 0, true)
	if err != nil {
		t.Fatal(err)
	}
	target, _ = mustPlace(t, s, target.ID, "agent-b")
	if _, err := s.db.Exec(`UPDATE desktop_panes SET status = 'melted' WHERE session_id = 'agent-b'`); err != nil {
		t.Fatal(err)
	}

	_, err = s.MoveLeaf(LeafMoveRequest{
		SourceDesktopID: source.ID, TargetDesktopID: target.ID, LeafID: paneA, Direction: layouttree.DirectionVertical,
	})
	wantCode(t, err, profiles.CodeInvalid)

	after := wantOnlyPane(t, s, source.ID, paneA)
	if after.Revision != source.Revision {
		t.Fatalf("the failed move took the source from revision %d to %d", source.Revision, after.Revision)
	}
	if placement, placed, err := s.SessionPlacement("agent-a"); err != nil || !placed || placement.DesktopID != source.ID {
		t.Fatalf("agent-a is at %+v (placed=%v, err=%v), want the source desktop", placement, placed, err)
	}
}
