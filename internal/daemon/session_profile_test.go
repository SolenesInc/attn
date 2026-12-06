package daemon

import (
	"encoding/json"
	"net"
	"testing"

	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func defaultProfileID(t testing.TB, s *store.Store) string {
	t.Helper()
	profile, err := s.MostRecentlyUsedProfile()
	if err != nil {
		t.Fatalf("read the default profile: %v", err)
	}
	return profile.ID
}

func createTestProfile(t testing.TB, s *store.Store, name string) profiles.Profile {
	t.Helper()
	profile, _, err := s.CreateProfile(name)
	if err != nil {
		t.Fatalf("create profile %s: %v", name, err)
	}
	return profile
}

func deleteTestProfile(t testing.TB, s *store.Store, profileID string) {
	t.Helper()
	profile, err := s.GetProfile(profileID)
	if err != nil {
		t.Fatalf("read profile %s: %v", profileID, err)
	}
	if _, _, err := s.DeleteProfile(profileID, profile.Revision, 0); err != nil {
		t.Fatalf("delete profile %s: %v", profileID, err)
	}
}

func placeTestSession(t testing.TB, d *Daemon, sessionID, desktopID string) profiles.Desktop {
	t.Helper()
	desktop, _, err := d.store.PlaceLaunchedSession(store.SessionPlacementRequest{
		DesktopID: desktopID, SessionID: protocol.SessionID(sessionID), Status: profiles.PaneStatusReady,
	})
	if err != nil {
		t.Fatalf("place %s on desktop %q: %v", sessionID, desktopID, err)
	}
	return desktop
}

func focusTestAgent(t testing.TB, d *Daemon, sessionID string) {
	t.Helper()
	placement, placed, err := d.store.SessionPlacement(protocol.SessionID(sessionID))
	if err != nil {
		t.Fatalf("read the placement of %s: %v", sessionID, err)
	}
	if !placed {
		profile, err := d.store.MostRecentlyUsedProfile()
		if err != nil {
			t.Fatalf("read the most recent profile: %v", err)
		}
		if session := d.store.Get(protocol.SessionID(sessionID)); session != nil && session.ProfileID == "" {
			session.ProfileID = profile.ID
			if err := d.store.AddChecked(session); err != nil {
				t.Fatalf("give %s its initial profile: %v", sessionID, err)
			}
		}
		placeTestSession(t, d, sessionID, profile.CurrentDesktopID)
		if placement, _, err = d.store.SessionPlacement(protocol.SessionID(sessionID)); err != nil {
			t.Fatalf("read the placement of %s: %v", sessionID, err)
		}
	}
	if _, err := d.store.SetCurrentDesktop(placement.ProfileID, placement.DesktopID); err != nil {
		t.Fatal(err)
	}
	profile, _, err := d.store.SetActivePane(placement.DesktopID, placement.PaneID)
	if err != nil {
		t.Fatalf("focus %s: %v", sessionID, err)
	}
	if _, err := d.store.SelectProfile(profile.ID); err != nil {
		t.Fatalf("select profile %s: %v", profile.ID, err)
	}
	d.publishArrangementChanged(profile.ID)
}

func injectTestSession(t testing.TB, d *Daemon, session protocol.Session) {
	t.Helper()
	serverConn, clientConn := net.Pipe()
	defer clientConn.Close()
	go func() {
		d.handleInjectTestSession(serverConn, &protocol.InjectTestSessionMessage{Cmd: protocol.CmdInjectTestSession, Session: session})
		_ = serverConn.Close()
	}()
	var response protocol.Response
	if err := json.NewDecoder(clientConn).Decode(&response); err != nil {
		t.Fatalf("decode inject response: %v", err)
	}
	if !response.Ok {
		t.Fatalf("inject %s: %s", session.ID, protocol.Deref(response.Error))
	}
}

func TestSpawnBesideAFocusedTileDocksTheAgentBesideIt(t *testing.T) {
	d, _, client, cwd := newSpawnCharacterizationDaemon(t)
	profile, err := d.store.MostRecentlyUsedProfile()
	if err != nil {
		t.Fatal(err)
	}
	desktop, err := d.store.GetDesktop(profile.CurrentDesktopID)
	if err != nil {
		t.Fatal(err)
	}
	notebook, err := d.resolvedDesktopTileDock(desktop.ID, desktopTileDock{tileID: "tile-notebook", tileKind: "notebook", edge: protocol.LayoutDockEdgeRight})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := d.store.EditDesktopArrangement(desktop.ID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		return dockTileOnDesktop(desktop, notebook)
	}); err != nil {
		t.Fatal(err)
	}

	spawn := spawnCharacterizationMessage("beside-tile", profile.ID, cwd)
	spawn.Placement = &protocol.SessionPlacement{AnchorPaneID: protocol.Ptr("tile-notebook")}
	d.handleSpawnSession(client, spawn)

	result := expectSpawnResult(t, client, string(spawn.ID), true)
	if result.PaneID == nil {
		t.Fatalf("spawn_result = %+v, want the agent placed beside the tile", result)
	}
	tree := desktopTree(t, d, desktop.ID)
	if tree.Type != "split" || tree.Children[0].TileID != "tile-notebook" || tree.Children[1].PaneID != protocol.Deref(result.PaneID) {
		t.Fatalf("desktop tree %+v, want the notebook then the new agent's pane", tree)
	}
}
