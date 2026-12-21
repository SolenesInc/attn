package daemon

import (
	"errors"
	"strings"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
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
		desktop.Tree = aloneOnDesktop(desktop.Tree, dock)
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

func aloneOnDesktop(tree layouttree.Node, dock desktopTileDock) layouttree.Node {
	if tree.Type != "tile" || tree.TileID != dock.tileID {
		return layouttree.Node{Type: "tile", TileID: dock.tileID, TileKind: dock.tileKind, TileParams: dock.params, TileSessionID: dock.sessionID}
	}
	tree, _ = layouttree.UpdateTileParams(tree, dock.tileID, dock.params)
	if dock.sessionID != "" {
		tree, _ = layouttree.UpdateTileSessionID(tree, dock.tileID, dock.sessionID)
	}
	return tree
}

func (d *Daemon) handleDesktopDockTile(client *wsClient, msg *protocol.DesktopDockTileMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		dock, err := d.resolvedDesktopTileDock(msg.DesktopID, desktopTileDock{
			tileID:    strings.TrimSpace(msg.TileID),
			tileKind:  strings.TrimSpace(msg.TileKind),
			params:    strings.TrimSpace(protocol.Deref(msg.TileParams)),
			sessionID: protocol.TrimID(protocol.Deref(msg.TileSessionID)),
			anchorID:  protocol.Deref(msg.AnchorID),
			edge:      msg.Edge,
			share:     protocol.Deref(msg.TileShare),
		})
		if err != nil {
			return profileActionOutcome{}, err
		}
		desktop, err := d.clientStore(client).EditDesktopArrangement(msg.DesktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
			return dockTileOnDesktop(desktop, dock)
		})
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) resolvedDesktopTileDock(desktopID string, dock desktopTileDock) (desktopTileDock, error) {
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
		dock.params, err = d.validatedNewTileParams(desktop.ProfileID, dock.tileKind, dock.params)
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
	dock.params, err = d.effectiveTileParams(desktop.ProfileID, existing, dock.params)
	if err == nil && dock.tileKind == string(layouttree.TileKindSeed) {
		err = d.requireSeedInProfile(dock.params, desktop.ProfileID, false)
	}
	return dock, err
}

func (d *Daemon) effectiveTileParams(profileID string, tile layouttree.TileLeaf, requested string) (string, error) {
	if requested == "" || requested == tile.TileParams {
		return tile.TileParams, nil
	}
	if tile.TileKind == string(layouttree.TileKindMarkdown) {
		want, wantErr := d.markdownTileDocument(requested)
		if shown, err := d.markdownTileDocument(tile.TileParams); wantErr == nil && err == nil && shown == want {
			return d.storedTileParams(shown), nil
		}
		return "", profiles.Errorf(profiles.CodeInvalid, "markdown tile %s keeps its file %s; dock a new tile for another file", tile.TileID, tile.TileParams)
	}
	if tile.TileKind == string(layouttree.TileKindModule) {
		want, err := d.moduleTileParams(requested)
		if err != nil {
			return "", err
		}
		if shown, err := d.moduleTileParams(tile.TileParams); err == nil && shown == want {
			return shown, nil
		}
		return "", profiles.Errorf(profiles.CodeInvalid, "module tile %s keeps its screen %s; dock a new tile for another screen", tile.TileID, tile.TileParams)
	}
	return d.validatedTileParams(profileID, tile.TileKind, requested)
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

func (d *Daemon) validatedNewTileParams(profileID, kind, params string) (string, error) {
	switch layouttree.TileKind(kind) {
	case layouttree.TileKindMarkdown:
		if view, named := profiles.ViewNamed(params); named {
			return d.storedViewTileParams(profileID, view)
		}
		document, err := d.markdownTileDocument(params)
		if err != nil {
			return "", profiles.Errorf(profiles.CodeInvalid, "%v", err)
		}
		return d.storedTileParams(document), nil
	case layouttree.TileKindBrowser:
		if params == "" {
			return "", nil
		}
		return d.validatedTileParams(profileID, kind, params)
	case layouttree.TileKindSeed, layouttree.TileKindNotebook, layouttree.TileKindArtifact:
		return d.validatedTileParams(profileID, kind, params)
	case layouttree.TileKindMachines:
		return "", nil
	case layouttree.TileKindModule:
		return d.moduleTileParams(params)
	case layouttree.TileKindSurface:
		return d.surfaceTileParams(profileID, params)
	}
	return "", profiles.Errorf(profiles.CodeInvalid, "tile kind %q is not one of markdown, browser, seed, notebook, machines, artifact, module or surface", kind)
}

func (d *Daemon) validatedTileParams(profileID, kind, params string) (string, error) {
	switch kind {
	case string(layouttree.TileKindArtifact):
		return d.artifactTileParams(profileID, params)
	case string(layouttree.TileKindSurface):
		return d.surfaceTileParams(profileID, params)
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
	params    string
	hasParams bool
	sessionID protocol.SessionID
	tabs      []layouttree.Tab
	tabShown  int
}

const (
	// A wide browser tile shows ~15 tabs before clipping; 256 tabs and 128-rune ids sit past real
	// use as tripwires against malformed payloads.
	browserTabTitleRunes = 256
	browserMaxTabs       = 256
	browserTabIDRunes    = 128
)

func browserTabsOf(tabs []protocol.BrowserTab, shown *int) ([]layouttree.Tab, int, error) {
	if tabs == nil {
		if shown != nil {
			return nil, 0, profiles.Errorf(profiles.CodeInvalid, "tile_tab_shown needs tile_tabs")
		}
		return nil, 0, nil
	}
	if len(tabs) == 0 {
		return nil, 0, profiles.Errorf(profiles.CodeInvalid, "tile_tabs must not be empty")
	}
	if len(tabs) > browserMaxTabs {
		return nil, 0, profiles.Errorf(profiles.CodeInvalid, "tile_tabs has %d tabs; at most %d are supported", len(tabs), browserMaxTabs)
	}
	at := protocol.Deref(shown)
	if at < 0 || at >= len(tabs) {
		return nil, 0, profiles.Errorf(profiles.CodeInvalid, "tile_tab_shown %d is not one of the %d tabs", at, len(tabs))
	}
	parsed := make([]layouttree.Tab, 0, len(tabs))
	ids := make(map[string]bool, len(tabs))
	for i, tab := range tabs {
		id := strings.TrimSpace(tab.ID)
		if id == "" {
			return nil, 0, profiles.Errorf(profiles.CodeInvalid, "tab %d has no id", i)
		}
		if len([]rune(id)) > browserTabIDRunes {
			return nil, 0, profiles.Errorf(profiles.CodeInvalid, "tab %d id is too long (at most %d characters)", i, browserTabIDRunes)
		}
		if ids[id] {
			return nil, 0, profiles.Errorf(profiles.CodeInvalid, "tab id %s is used by two tabs", id)
		}
		ids[id] = true
		url, err := validateBrowserURL(tab.URL)
		if err != nil {
			return nil, 0, profiles.Errorf(profiles.CodeInvalid, "tab %d: %v", i, err)
		}
		parsed = append(parsed, layouttree.Tab{ID: id, URL: url, Title: cutRunes(strings.TrimSpace(protocol.Deref(tab.Title)), browserTabTitleRunes)})
	}
	return parsed, at, nil
}

func cutRunes(text string, most int) string {
	runes := []rune(text)
	if len(runes) <= most {
		return text
	}
	return string(runes[:most])
}

func (d *Daemon) checkedDesktopTileUpdate(desktopID string, update desktopTileUpdate) (desktopTileUpdate, error) {
	if update.tileID == "" || (!update.hasParams && update.sessionID == "" && update.tabs == nil) {
		return update, profiles.Errorf(profiles.CodeInvalid, "updating a tile needs tile_id and tile_params, tile_tabs or tile_session_id")
	}
	if update.hasParams && update.tabs != nil {
		return update, profiles.Errorf(profiles.CodeInvalid, "tile_tabs sets tile_params from the shown tab; send one of them")
	}
	desktop, err := d.store.GetDesktop(desktopID)
	if err != nil {
		return update, err
	}
	tile, found := tileLeafByID(desktop.Tree, update.tileID)
	if !found {
		return update, profiles.Errorf(profiles.CodeNotFound, "tile %s does not belong to desktop %s", update.tileID, desktopID)
	}
	if err := d.checkedTileSession(desktop, update.sessionID); err != nil {
		return update, err
	}
	if update.tabs != nil && tile.TileKind != string(layouttree.TileKindBrowser) {
		return update, profiles.Errorf(profiles.CodeInvalid, "tile %s is a %s tile; only a browser tile has tabs", update.tileID, tile.TileKind)
	}
	if !update.hasParams {
		return update, nil
	}
	if update.params == "" {
		switch layouttree.TileKind(tile.TileKind) {
		case layouttree.TileKindNotebook, layouttree.TileKindBrowser:
			return update, nil
		}
		return update, profiles.Errorf(profiles.CodeInvalid, "a %s tile cannot drop its tile_params; only a notebook tile falls back to the default root, and a browser tile to an empty tab", tile.TileKind)
	}
	if tile.TileKind == string(layouttree.TileKindSeed) {
		if err := d.requireSeedInProfile(update.params, desktop.ProfileID, false); err != nil {
			return update, err
		}
	}
	update.params, err = d.effectiveTileParams(desktop.ProfileID, tile, update.params)
	return update, err
}

func applyDesktopTileUpdate(desktop profiles.Desktop, update desktopTileUpdate) (profiles.Desktop, error) {
	next, found := desktop.Tree, true
	if update.hasParams {
		next, found = layouttree.UpdateTileParams(next, update.tileID, update.params)
	}
	if found && update.tabs != nil {
		next, found = layouttree.UpdateTileTabs(next, update.tileID, update.tabs, update.tabShown)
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
		tabs, tabShown, err := browserTabsOf(msg.TileTabs, msg.TileTabShown)
		if err != nil {
			return profileActionOutcome{}, err
		}
		update, err := d.checkedDesktopTileUpdate(msg.DesktopID, desktopTileUpdate{
			tileID:    strings.TrimSpace(msg.TileID),
			params:    strings.TrimSpace(protocol.Deref(msg.TileParams)),
			hasParams: msg.TileParams != nil,
			sessionID: protocol.TrimID(protocol.Deref(msg.TileSessionID)),
			tabs:      tabs,
			tabShown:  tabShown,
		})
		if err != nil {
			return profileActionOutcome{}, err
		}
		desktop, err := d.clientStore(client).EditDesktopArrangement(msg.DesktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
			return applyDesktopTileUpdate(desktop, update)
		})
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) artifactTileParams(profileID, link string) (string, error) {
	id, _, _ := strings.Cut(strings.TrimPrefix(link, artifactAddressStart), "#")
	if !strings.HasPrefix(link, artifactAddressStart) || !strings.HasPrefix(id, artifactIDPrefix) {
		return "", profiles.Errorf(profiles.CodeInvalid, "an artifact tile opens a link such as %sart-7k3f9m#b, not %q", artifactAddressStart, link)
	}
	artifact, err := d.profileStore(profileID).Artifact(id)
	switch {
	case errors.Is(err, store.ErrArtifactNotFound) || profiles.CodeOf(err) == profiles.CodeCrossProfile:
		return "", profiles.Errorf(profiles.CodeNotFound, "no artifact %s in this desktop's profile", id)
	case err != nil:
		return "", err
	case !artifact.WithdrawnAt.IsZero():
		return "", profiles.Errorf(profiles.CodeInvalid, "artifact %s was withdrawn", id)
	}
	return link, nil
}
