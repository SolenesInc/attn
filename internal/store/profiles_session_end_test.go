package store

import (
	"testing"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
)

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
	if _, err := s.home.db.Exec(`UPDATE desktop_panes SET status = 'melted' WHERE session_id = 'agent-b'`); err != nil {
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
