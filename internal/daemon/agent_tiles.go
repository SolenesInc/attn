package daemon

import (
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

type agentLocation struct {
	sessionID protocol.SessionID
	profileID string
	desktopID string
	paneID    string
}

func (d *Daemon) currentAgent(callerSessionID protocol.SessionID) (agentLocation, error) {
	return d.currentAgentInProfile(callerSessionID, "")
}

func (d *Daemon) currentAgentInProfile(callerSessionID protocol.SessionID, selectedProfile string) (agentLocation, error) {
	if sessionID := protocol.TrimID(callerSessionID); sessionID != "" {
		location, err := d.agentLocation(sessionID)
		if err != nil {
			return agentLocation{}, err
		}
		if selectedProfile != "" && location.profileID != selectedProfile {
			return agentLocation{}, profiles.Errorf(profiles.CodeCrossProfile, "session %s belongs to profile %q, not %q", sessionID, location.profileID, selectedProfile)
		}
		return location, nil
	}
	var (
		profile profiles.Profile
		err     error
	)
	if selectedProfile != "" {
		profile, err = d.store.GetProfile(selectedProfile)
	} else {
		profile, err = d.store.MostRecentlyUsedProfile()
	}
	if err != nil {
		return agentLocation{}, err
	}
	location := agentLocation{profileID: profile.ID, desktopID: profile.CurrentDesktopID}
	if location.desktopID == "" {
		return location, nil
	}
	desktop, err := d.store.GetDesktop(location.desktopID)
	if err != nil {
		return agentLocation{}, err
	}
	location.paneID = desktop.ActivePaneID
	for _, pane := range desktop.Panes {
		if pane.PaneID == desktop.ActivePaneID && pane.Kind == profiles.PaneKindAgent {
			location.sessionID = pane.SessionID
		}
	}
	return location, nil
}

func (d *Daemon) agentLocation(sessionID protocol.SessionID) (agentLocation, error) {
	profileID, err := d.store.SessionProfileID(sessionID)
	if err != nil {
		return agentLocation{}, err
	}
	if profileID == "" {
		return agentLocation{}, profiles.Errorf(profiles.CodeNotFound, "session %s belongs to no profile", sessionID)
	}
	location := agentLocation{sessionID: sessionID, profileID: profileID}
	placement, placed, err := d.store.SessionPlacement(sessionID)
	if err != nil {
		return agentLocation{}, err
	}
	if placed {
		location.desktopID, location.paneID = placement.DesktopID, placement.PaneID
		return location, nil
	}
	profile, err := d.store.LiveProfile(profileID)
	if err != nil {
		return agentLocation{}, err
	}
	location.desktopID = profile.CurrentDesktopID
	return location, nil
}

type agentTile struct {
	tileID     string
	tileKind   string
	params     string
	keepParams bool
	sessionID  protocol.SessionID
}

func (d *Daemon) openAgentTile(location agentLocation, tile agentTile, focus bool) (profiles.Desktop, string, error) {
	if location.desktopID == "" {
		return profiles.Desktop{}, "", profiles.Errorf(profiles.CodeNotFound, "profile %s has no current desktop to open a %s tile on", location.profileID, tile.tileKind)
	}
	if location.sessionID != "" {
		if placed, err := d.agentLocation(location.sessionID); err == nil {
			location = placed
		}
	}
	desktop, err := d.store.GetDesktop(location.desktopID)
	if err != nil {
		return desktop, "", err
	}
	tileID := d.openTileID(desktop, tile)
	edit, err := d.agentTileEdit(desktop, location.paneID, tile, tileID, focus)
	if err != nil {
		return desktop, "", err
	}
	updated, err := d.store.EditDesktopArrangement(desktop.ID, edit)
	if err != nil {
		return updated, "", err
	}
	d.publishArrangementChanged(updated.ProfileID)
	return updated, tileID, nil
}

func (d *Daemon) openTileID(desktop profiles.Desktop, tile agentTile) string {
	if tile.tileKind != string(layouttree.TileKindMarkdown) {
		return tile.tileID
	}
	want, err := d.markdownTileDocument(tile.params)
	if err != nil {
		return tile.tileID
	}
	for _, leaf := range layouttree.TileLeaves(desktop.Tree) {
		if leaf.TileKind != tile.tileKind {
			continue
		}
		if shown, err := d.markdownTileDocument(leaf.TileParams); err == nil && shown == want {
			return leaf.TileID
		}
	}
	return tile.tileID
}

func (d *Daemon) agentTileEdit(desktop profiles.Desktop, anchorPaneID string, tile agentTile, tileID string, takesFocus bool) (func(profiles.Desktop) (profiles.Desktop, error), error) {
	if _, docked := tileLeafByID(desktop.Tree, tileID); docked {
		hasParams := !tile.keepParams && tile.params != ""
		var update desktopTileUpdate
		var err error
		if hasParams || tile.sessionID != "" {
			update, err = d.checkedDesktopTileUpdate(desktop.ID, desktopTileUpdate{tileID: tileID, params: tile.params, hasParams: hasParams, sessionID: tile.sessionID}, nil)
		}
		return func(desktop profiles.Desktop) (profiles.Desktop, error) {
			updated := desktop
			if hasParams || tile.sessionID != "" {
				var applyErr error
				updated, applyErr = applyDesktopTileUpdate(desktop, update)
				if applyErr != nil {
					return updated, applyErr
				}
			}
			updated.Tree, _ = layouttree.UpdateTileSessionID(updated.Tree, tileID, tile.sessionID)
			updated.Tree, _ = layouttree.RequestTileShow(updated.Tree, tileID)
			if takesFocus {
				updated.ActivePaneID = tileID
			}
			return updated, nil
		}, err
	}
	dock, err := d.resolvedDesktopTileDock(desktop.ID, desktopTileDock{
		tileID:    tileID,
		tileKind:  tile.tileKind,
		params:    tile.params,
		sessionID: tile.sessionID,
		anchorID:  anchorPaneID,
		edge:      protocol.LayoutDockEdgeRight,
	}, nil)
	dock.keepActive = !takesFocus
	return func(desktop profiles.Desktop) (profiles.Desktop, error) {
		return dockTileOnDesktop(desktop, dock)
	}, err
}
