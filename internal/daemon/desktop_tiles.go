package daemon

import (
	"strings"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

func tileLeafByID(tree layouttree.Node, tileID string) (layouttree.TileLeaf, bool) {
	for _, leaf := range layouttree.TileLeaves(tree) {
		if leaf.TileID == tileID {
			return leaf, true
		}
	}
	return layouttree.TileLeaf{}, false
}

func dockAnchor(desktop profiles.Desktop, requested, tileID string) string {
	for _, candidate := range []string{strings.TrimSpace(requested), desktop.ActivePaneID} {
		if candidate != "" && candidate != tileID && layouttree.HasLeaf(desktop.Tree, candidate) {
			return candidate
		}
	}
	for _, leafID := range append(layouttree.PaneIDs(desktop.Tree), layouttree.TileIDs(desktop.Tree)...) {
		if leafID != tileID {
			return leafID
		}
	}
	return ""
}

type desktopTileDock struct {
	tileID     string
	tileKind   string
	params     string
	sessionID  protocol.SessionID
	anchorID   string
	edge       protocol.LayoutDockEdge
	share      float64
	keepActive bool
}

const defaultTileFraction = 0.32

func dockTileOnDesktop(desktop profiles.Desktop, dock desktopTileDock) (profiles.Desktop, error) {
	if layouttree.HasPane(desktop.Tree, dock.tileID) {
		return desktop, profiles.Errorf(profiles.CodeInvalid, "%s is a pane of desktop %s, not a tile", dock.tileID, desktop.ID)
	}
	anchor := dockAnchor(desktop, dock.anchorID, dock.tileID)
	if !dock.keepActive {
		desktop.ActivePaneID = dock.tileID
	}
	if anchor == "" {
		desktop.Tree = layouttree.Node{Type: "tile", TileID: dock.tileID, TileKind: dock.tileKind, TileParams: dock.params, TileSessionID: dock.sessionID}
		return desktop, nil
	}
	share := defaultTileFraction
	if fraction, ok := layouttree.TileFractionByID(desktop.Tree, dock.tileID); ok && fraction > 0 && fraction < 1 {
		share = fraction
	}
	if dock.share > 0 && dock.share < 1 {
		share = dock.share
	}
	direction, before := layoutDockEdge(dock.edge)
	if direction == layouttree.DirectionVertical {
		next, ok := layouttree.DockTileBesideColumn(desktop.Tree, anchor, before, func() string { return "split-" + uuid.NewString() }, dock.tileID, dock.tileKind, dock.params, dock.sessionID)
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeInvalid, "tile %s could not dock beside the column of %s on desktop %s", dock.tileID, anchor, desktop.ID)
		}
		desktop.Tree = next
		return desktop, nil
	}
	firstChildShare := share
	if !before {
		firstChildShare = 1 - share
	}
	next, ok := layouttree.DockTile(desktop.Tree, anchor, direction, before, "split-"+uuid.NewString(), dock.tileID, dock.tileKind, dock.params, dock.sessionID, firstChildShare)
	if !ok {
		return desktop, profiles.Errorf(profiles.CodeInvalid, "tile %s could not dock beside %s on desktop %s", dock.tileID, anchor, desktop.ID)
	}
	desktop.Tree = next
	return desktop, nil
}

func (d *Daemon) handleDesktopDockTile(client *wsClient, msg *protocol.DesktopDockTileMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		req := desktopTileDock{
			tileID:    strings.TrimSpace(msg.TileID),
			tileKind:  strings.TrimSpace(msg.TileKind),
			params:    strings.TrimSpace(protocol.Deref(msg.TileParams)),
			sessionID: protocol.TrimID(protocol.Deref(msg.TileSessionID)),
			anchorID:  protocol.Deref(msg.AnchorID),
			edge:      msg.Edge,
			share:     protocol.Deref(msg.TileShare),
		}
		apply := func(verified *tileDocument) (profileActionOutcome, error) {
			dock, err := d.resolvedDesktopTileDock(msg.DesktopID, req, verified)
			if err != nil {
				return profileActionOutcome{}, err
			}
			desktop, err := d.store.EditDesktopArrangement(msg.DesktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
				return dockTileOnDesktop(desktop, dock)
			})
			return d.desktopChanged(desktop), err
		}
		if doc, need := d.uncachedRemoteEditForDock(msg.DesktopID, req); need {
			return profileActionOutcome{finish: func() (profileActionOutcome, error) {
				if err := d.checkMarkdownEditAllowed(doc); err != nil {
					return profileActionOutcome{}, err
				}
				return apply(&doc)
			}}, nil
		}
		return apply(nil)
	})
}

func (d *Daemon) uncachedRemoteEditDocument(params string) (tileDocument, bool) {
	if _, named := profiles.ViewNamed(params); named {
		return tileDocument{}, false
	}
	doc, mode, err := d.parseMarkdownTileParams(params)
	if err != nil || mode != markdownModeEdit || doc.host == "" {
		return tileDocument{}, false
	}
	if cached, _ := d.cachedMarkdownEditCheck(doc); cached {
		return tileDocument{}, false
	}
	return doc, true
}

func (d *Daemon) uncachedRemoteEditForDock(desktopID string, dock desktopTileDock) (tileDocument, bool) {
	if dock.tileID == "" || dock.tileKind != string(layouttree.TileKindMarkdown) {
		return tileDocument{}, false
	}
	desktop, err := d.store.GetDesktop(desktopID)
	if err != nil {
		return tileDocument{}, false
	}
	if existing, docked := tileLeafByID(desktop.Tree, dock.tileID); docked {
		if existing.TileKind != dock.tileKind || dock.params == "" || dock.params == existing.TileParams {
			return tileDocument{}, false
		}
		shown, _, err := d.parseMarkdownTileParams(existing.TileParams)
		doc, ok := d.uncachedRemoteEditDocument(dock.params)
		return doc, ok && err == nil && shown == doc
	}
	return d.uncachedRemoteEditDocument(dock.params)
}

func (d *Daemon) resolvedDesktopTileDock(desktopID string, dock desktopTileDock, verified *tileDocument) (desktopTileDock, error) {
	if dock.tileID == "" {
		return dock, profiles.Errorf(profiles.CodeInvalid, "docking a tile needs tile_id")
	}
	desktop, err := d.store.GetDesktop(desktopID)
	if err != nil {
		return dock, err
	}
	if err := d.checkedTileSession(desktop, dock.sessionID); err != nil {
		return dock, err
	}
	existing, docked := tileLeafByID(desktop.Tree, dock.tileID)
	if !docked {
		dock.params, err = d.validatedNewTileParams(desktop.ProfileID, dock.tileKind, dock.params, verified)
		if err == nil && dock.tileKind == string(layouttree.TileKindSeed) {
			err = d.requireSeedInProfile(dock.params, desktop.ProfileID, false)
		}
		return dock, err
	}
	if existing.TileKind != dock.tileKind {
		return dock, profiles.Errorf(profiles.CodeInvalid, "tile %s is a %s tile and cannot be docked as %s; dock a new tile instead", dock.tileID, existing.TileKind, dock.tileKind)
	}
	if dock.sessionID == "" {
		dock.sessionID = existing.TileSessionID
	}
	dock.params, err = d.effectiveTileParams(existing, dock.params, verified)
	if err == nil && dock.tileKind == string(layouttree.TileKindSeed) {
		err = d.requireSeedInProfile(dock.params, desktop.ProfileID, false)
	}
	return dock, err
}

func (d *Daemon) effectiveTileParams(tile layouttree.TileLeaf, requested string, verified *tileDocument) (string, error) {
	if requested == "" || requested == tile.TileParams {
		return tile.TileParams, nil
	}
	if tile.TileKind == string(layouttree.TileKindMarkdown) {
		want, wantMode, wantErr := d.parseMarkdownTileParams(requested)
		if shown, _, err := d.parseMarkdownTileParams(tile.TileParams); wantErr == nil && err == nil && shown == want {
			if wantMode == markdownModeEdit && (verified == nil || *verified != shown) {
				if err := d.checkMarkdownEditAllowed(shown); err != nil {
					return "", err
				}
			}
			return d.storedTileParamsWithMode(shown, wantMode), nil
		}
		return "", profiles.Errorf(profiles.CodeInvalid, "markdown tile %s keeps its file %s; dock a new tile for another file", tile.TileID, tile.TileParams)
	}
	return d.validatedTileParams(tile.TileKind, requested)
}

func (d *Daemon) checkedTileSession(desktop profiles.Desktop, sessionID protocol.SessionID) error {
	if sessionID == "" {
		return nil
	}
	if d.store.Get(sessionID) == nil {
		return profiles.Errorf(profiles.CodeNotFound, "session %s does not exist", sessionID)
	}
	profileID, err := d.store.SessionProfileID(sessionID)
	if err != nil {
		return err
	}
	if profileID != desktop.ProfileID {
		return profiles.Errorf(profiles.CodeCrossProfile, "session %s belongs to profile %q and desktop %s to profile %q; a tile can only follow an agent of its own profile", sessionID, profileID, desktop.ID, desktop.ProfileID)
	}
	return nil
}

func (d *Daemon) validatedNewTileParams(profileID, kind, params string, verified *tileDocument) (string, error) {
	switch layouttree.TileKind(kind) {
	case layouttree.TileKindMarkdown:
		if view, named := profiles.ViewNamed(params); named {
			return d.storedViewTileParams(profileID, view)
		}
		document, mode, err := d.parseMarkdownTileParams(params)
		if err != nil {
			return "", profiles.Errorf(profiles.CodeInvalid, "%v", err)
		}
		if mode == markdownModeEdit && (verified == nil || *verified != document) {
			if err := d.checkMarkdownEditAllowed(document); err != nil {
				return "", err
			}
		}
		return d.storedTileParamsWithMode(document, mode), nil
	case layouttree.TileKindBrowser:
		if params == "" {
			return "", nil
		}
		return d.validatedTileParams(kind, params)
	case layouttree.TileKindSeed, layouttree.TileKindNotebook:
		return d.validatedTileParams(kind, params)
	case layouttree.TileKindMachines:
		return "", nil
	}
	return "", profiles.Errorf(profiles.CodeInvalid, "tile kind %q is not one of markdown, browser, seed, notebook or machines", kind)
}

func (d *Daemon) validatedTileParams(kind, params string) (string, error) {
	switch kind {
	case string(layouttree.TileKindBrowser):
		url, err := validateBrowserURL(params)
		if err != nil {
			return "", profiles.Errorf(profiles.CodeInvalid, "%v", err)
		}
		return url, nil
	case string(layouttree.TileKindNotebook):
		return params, nil
	case string(layouttree.TileKindSeed):
		if _, _, err := d.readSeed(params); err != nil {
			return "", profiles.Errorf(profiles.CodeNotFound, "%v", err)
		}
		return params, nil
	default:
		return "", profiles.Errorf(profiles.CodeInvalid, "tile parameters cannot be updated for tile kind %q", kind)
	}
}

type desktopTileUpdate struct {
	tileID    string
	tileKind  string
	params    string
	hasParams bool
	sessionID protocol.SessionID
}

func (d *Daemon) uncachedRemoteEditForUpdate(desktopID string, update desktopTileUpdate) (tileDocument, bool) {
	if update.tileID == "" || !update.hasParams || update.params == "" {
		return tileDocument{}, false
	}
	desktop, err := d.store.GetDesktop(desktopID)
	if err != nil {
		return tileDocument{}, false
	}
	tile, found := tileLeafByID(desktop.Tree, update.tileID)
	if !found || tile.TileKind != string(layouttree.TileKindMarkdown) || update.params == tile.TileParams {
		return tileDocument{}, false
	}
	shown, _, err := d.parseMarkdownTileParams(tile.TileParams)
	doc, ok := d.uncachedRemoteEditDocument(update.params)
	return doc, ok && err == nil && shown == doc
}

func (d *Daemon) checkedDesktopTileUpdate(desktopID string, update desktopTileUpdate, verified *tileDocument) (desktopTileUpdate, error) {
	if update.tileID == "" || (!update.hasParams && update.sessionID == "") {
		return update, profiles.Errorf(profiles.CodeInvalid, "updating a tile needs tile_id and tile_params or tile_session_id")
	}
	desktop, err := d.store.GetDesktop(desktopID)
	if err != nil {
		return update, err
	}
	tile, found := tileLeafByID(desktop.Tree, update.tileID)
	if !found {
		return update, profiles.Errorf(profiles.CodeNotFound, "tile %s does not belong to desktop %s", update.tileID, desktopID)
	}
	update.tileKind = tile.TileKind
	if err := d.checkedTileSession(desktop, update.sessionID); err != nil {
		return update, err
	}
	if !update.hasParams {
		return update, nil
	}
	if update.params == "" {
		if tile.TileKind != string(layouttree.TileKindNotebook) {
			return update, profiles.Errorf(profiles.CodeInvalid, "a %s tile cannot drop its tile_params; only a notebook tile falls back to the default root", tile.TileKind)
		}
		return update, nil
	}
	if tile.TileKind == string(layouttree.TileKindSeed) {
		if err := d.requireSeedInProfile(update.params, desktop.ProfileID, false); err != nil {
			return update, err
		}
	}
	update.params, err = d.effectiveTileParams(tile, update.params, verified)
	return update, err
}

func applyDesktopTileUpdate(desktop profiles.Desktop, update desktopTileUpdate) (profiles.Desktop, error) {
	next, found := desktop.Tree, true
	if update.hasParams {
		next, found = layouttree.UpdateTileParams(next, update.tileID, update.params)
	}
	if found && update.sessionID != "" {
		next, found = layouttree.UpdateTileSessionID(next, update.tileID, update.sessionID)
	}
	if !found {
		return desktop, profiles.Errorf(profiles.CodeNotFound, "tile %s does not belong to desktop %s", update.tileID, desktop.ID)
	}
	desktop.Tree = next
	return desktop, nil
}

func (d *Daemon) handleDesktopUpdateTile(client *wsClient, msg *protocol.DesktopUpdateTileMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		req := desktopTileUpdate{
			tileID:    strings.TrimSpace(msg.TileID),
			params:    strings.TrimSpace(protocol.Deref(msg.TileParams)),
			hasParams: msg.TileParams != nil,
			sessionID: protocol.TrimID(protocol.Deref(msg.TileSessionID)),
		}
		apply := func(verified *tileDocument) (profileActionOutcome, error) {
			update, err := d.checkedDesktopTileUpdate(msg.DesktopID, req, verified)
			if err != nil {
				return profileActionOutcome{}, err
			}
			desktop, err := d.store.EditDesktopArrangement(msg.DesktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
				return applyDesktopTileUpdate(desktop, update)
			})
			if err == nil && update.hasParams && update.tileKind == string(layouttree.TileKindMarkdown) {
				if doc, mode, parseErr := d.parseMarkdownTileParams(update.params); parseErr == nil && mode == "" {
					d.flushLiveDocForDocument(desktop.ProfileID, doc)
					d.bumpLocalTileDocument(doc)
				}
			}
			return d.desktopChanged(desktop), err
		}
		if doc, need := d.uncachedRemoteEditForUpdate(msg.DesktopID, req); need {
			return profileActionOutcome{finish: func() (profileActionOutcome, error) {
				if err := d.checkMarkdownEditAllowed(doc); err != nil {
					return profileActionOutcome{}, err
				}
				return apply(&doc)
			}}, nil
		}
		return apply(nil)
	})
}
