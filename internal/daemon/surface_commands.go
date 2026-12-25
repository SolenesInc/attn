package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"fmt"
	"path/filepath"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/surface"
)

func (d *Daemon) surfaceCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"surface guide": command.Typed(d.runSurfaceGuide),
		"surface open":  command.Typed(d.runSurfaceOpen),
		"surface ls":    command.Typed(d.runSurfaceLs),
		"surface read":  command.Typed(d.runSurfaceRead),
		"surface shot":  command.Typed(d.runSurfaceShot),
		"surface press": command.Typed(d.runSurfacePress),
		"surface close": command.Typed(d.runSurfaceClose),
	}
}

func (d *Daemon) runSurfaceGuide(_ context.Context, _ command.Caller, a command.SurfaceGuideArgs) (any, error) {
	if !d.on(setting.SurfacesEnabled) {
		return nil, setting.SurfacesEnabled.Refusal()
	}
	switch a.Part {
	case "":
		return command.Teaching(surface.Guide()), nil
	case "kinds":
		return command.Teaching(surface.Reference()), nil
	default:
		return nil, command.Refuse(command.CodeNotFound, "the surface guide has no part %s; pass kinds or leave it out", a.Part)
	}
}

func (d *Daemon) runSurfaceOpen(ctx context.Context, c command.Caller, a command.SurfaceOpenArgs) (any, error) {
	profile, err := d.surfacesProfile(c)
	if err != nil {
		return nil, err
	}
	if strings.TrimSpace(a.Path) == "" {
		return nil, command.Usage("pass a surface file path (or pipe lines into {attn surface open} on the CLI)")
	}
	path, _, err := d.callerPath(ctx, c, callerFile("path", a.Path))
	if err != nil {
		return nil, err
	}
	host := callerHost(ctx)
	read := protocol.TileDocumentReadMessage{Cmd: protocol.CmdTileDocumentRead, Path: path, ProfileID: profile.ID}
	if host != "" {
		read.Host = protocol.Ptr(host)
	}
	doc, err := Call[protocol.TileDocument](ctx, d.router(), read)
	if err != nil {
		return nil, d.tileDocumentError(host, err)
	}
	if doc.Error != nil {
		return nil, command.Refuse(command.CodeNotFound, "%s", *doc.Error)
	}
	frames, parsedTitle, err := surface.ParseInput([]byte(doc.Content))
	if err != nil {
		return nil, command.Refuse("bad_value", "%s: %v", path, err)
	}

	callerSession := protocol.TrimID(c.Session)
	if callerSession == "" {
		return nil, command.Refuse(command.CodeNoTarget, "opening a surface file requires a calling session; pass --session or run from an attn session")
	}
	loc, err := d.currentAgentInProfile(callerSession, profile.ID)
	if err != nil {
		return nil, err
	}

	title := cmp.Or(strings.TrimSpace(a.Title), strings.TrimSpace(parsedTitle), surfaceDefaultTitle(path))

	d.home.surfaces.mu.Lock()
	if d.home.surfaces.byID == nil {
		d.home.surfaces.byID = map[string]*sessionSurface{}
	}
	var s *sessionSurface
	if a.ID != "" {
		s = d.home.surfaces.byID[a.ID]
		if s == nil || s.profileID != profile.ID {
			d.home.surfaces.mu.Unlock()
			return nil, command.Refuse(command.CodeNotFound, "no surface %s in this profile", a.ID)
		}
		if a.Title != "" || parsedTitle != "" {
			s.title = title
		}
		s.filePath = path
		s.host = host
	} else {
		id := mintSurfaceID()
		for d.home.surfaces.byID[id] != nil {
			id = mintSurfaceID()
		}
		s = &sessionSurface{
			id:        id,
			profileID: profile.ID,
			sessionID: callerSession,
			title:     title,
			filePath:  path,
			host:      host,
			tileID:    surfaceTileID(id),
			tree:      surface.Load(nil),
		}
		d.home.surfaces.byID[id] = s
	}
	refused := surface.ApplyFrames(s.tree, frames)
	s.tree.ResolveMedia(filepath.Dir(path))
	changes := append(s.tree.Changes(s.id), surfaceMetaChanges(s.id, s.title, s.host)...)
	s.tree.Commit()
	nodeCount := s.tree.Count()
	tileID := cmp.Or(s.tileID, surfaceTileID(s.id))
	surfaceTitle := s.title
	surfaceID := s.id
	d.home.surfaces.mu.Unlock()

	params := encodeSurfaceTileParams(surfaceID, surfaceTitle, host)
	desktop, dockedTile, err := d.openAgentTile(loc, agentTile{
		tileID:    tileID,
		tileKind:  string(layouttree.TileKindSurface),
		params:    params,
		sessionID: loc.sessionID,
	}, !a.NoFocus)
	if err != nil {
		if a.ID == "" {
			d.home.surfaces.mu.Lock()
			delete(d.home.surfaces.byID, surfaceID)
			d.home.surfaces.mu.Unlock()
		}
		return nil, err
	}
	d.home.surfaces.mu.Lock()
	if held := d.home.surfaces.byID[surfaceID]; held != nil {
		held.desktopID = desktop.ID
		held.tileID = dockedTile
	}
	d.home.surfaces.mu.Unlock()

	d.broadcastSurfaceChanges(profile.ID, changes)

	result := protocol.SurfaceOpenResult{
		Surface:   surfaceID,
		Title:     optionalReason(surfaceTitle),
		Address:   surfaceAddress(surfaceID),
		DesktopID: desktop.ID,
		TileID:    dockedTile,
		Nodes:     nodeCount,
		Refused:   wireSurfaceRefusals(refused),
	}
	return result, nil
}

func surfaceDefaultTitle(path string) string {
	base := filepath.Base(path)
	for _, suffix := range []string{".surface.jsonl", ".surface.json", ".jsonl", ".json"} {
		if trimmed, ok := strings.CutSuffix(base, suffix); ok && trimmed != "" {
			return trimmed
		}
	}
	return base
}

func wireSurfaceRefusals(in []surface.Refusal) []protocol.SurfaceRefusal {
	if len(in) == 0 {
		return nil
	}
	out := make([]protocol.SurfaceRefusal, len(in))
	for i, r := range in {
		out[i] = protocol.SurfaceRefusal{Op: r.Op, ID: optionalReason(r.ID), Reason: r.Reason}
	}
	return out
}

func (d *Daemon) runSurfaceLs(_ context.Context, c command.Caller, _ command.SurfaceLsArgs) (any, error) {
	profile, err := d.surfacesProfile(c)
	if err != nil {
		return nil, err
	}
	d.home.surfaces.mu.Lock()
	defer d.home.surfaces.mu.Unlock()
	listings := []protocol.SurfaceListing{}
	for _, s := range d.home.surfaces.byID {
		if s.profileID != profile.ID {
			continue
		}
		item := protocol.SurfaceListing{
			Surface: s.id,
			Title:   optionalReason(s.title),
			Address: surfaceAddress(s.id),
			Nodes:   s.tree.Count(),
		}
		if s.sessionID != "" {
			item.SessionID = &s.sessionID
		}
		if s.desktopID != "" {
			item.DesktopID = protocol.Ptr(s.desktopID)
		}
		if s.tileID != "" {
			item.TileID = protocol.Ptr(s.tileID)
		}
		if s.stream != nil {
			item.Streaming = protocol.Ptr(true)
		}
		listings = append(listings, item)
	}
	slices.SortFunc(listings, func(a, b protocol.SurfaceListing) int {
		return strings.Compare(a.Surface, b.Surface)
	})
	return protocol.SurfaceListResult{Surfaces: listings}, nil
}

func (d *Daemon) runSurfaceRead(ctx context.Context, c command.Caller, a command.SurfaceReadArgs) (any, error) {
	profile, err := d.surfacesProfile(c)
	if err != nil {
		return nil, err
	}
	switch {
	case a.Path != "":
		path, _, err := d.callerPath(ctx, c, callerFile("path", a.Path))
		if err != nil {
			return nil, err
		}
		host := callerHost(ctx)
		read := protocol.TileDocumentReadMessage{Cmd: protocol.CmdTileDocumentRead, Path: path, ProfileID: profile.ID}
		if host != "" {
			read.Host = protocol.Ptr(host)
		}
		doc, err := Call[protocol.TileDocument](ctx, d.router(), read)
		if err != nil {
			return nil, d.tileDocumentError(host, err)
		}
		if doc.Error != nil {
			return nil, command.Refuse(command.CodeNotFound, "%s", *doc.Error)
		}
		frames, title, err := surface.ParseInput([]byte(doc.Content))
		if err != nil {
			return nil, command.Refuse("bad_value", "%s: %v", path, err)
		}
		tree := surface.Load(nil)
		refused := surface.ApplyFrames(tree, frames)
		return protocol.SurfaceReadResult{
			Surface: filepath.Base(path),
			Title:   optionalReason(title),
			Plain:   surface.Plain(tree),
			Nodes:   tree.Count(),
			Refused: wireSurfaceRefusals(refused),
		}, nil

	case strings.Contains(a.Surface, "/"):
		if !d.on(setting.ModulesEnabled) {
			return nil, setting.ModulesEnabled.Refusal()
		}
		modName, dataName, _ := strings.Cut(a.Surface, "/")
		source, err := d.home.modules.Running(profile.ID, modName)
		if err != nil {
			return nil, refusedModule(err)
		}
		if !source.Manifest.Surface(dataName) {
			return nil, command.Refuse(command.CodeNotFound, "%s has no surface %s", modName, dataName)
		}
		d.home.moduleData.mu.Lock()
		tree, err := d.moduleTreeLocked(profile.ID, source.Manifest)
		var held any
		if err == nil {
			held, _ = tree.Get([]string{dataName, "nodes"})
		}
		d.home.moduleData.mu.Unlock()
		if err != nil {
			return nil, err
		}
		loaded := surface.Load(held)
		return protocol.SurfaceReadResult{
			Surface: a.Surface,
			Plain:   surface.Plain(loaded),
			Nodes:   loaded.Count(),
		}, nil

	case a.Surface != "":
		s, err := d.lookupSessionSurface(profile.ID, a.Surface)
		if err != nil {
			return nil, err
		}
		d.home.surfaces.mu.Lock()
		plain := surface.Plain(s.tree)
		nodes := s.tree.Count()
		title := s.title
		var answers protocol.RecordUnknown
		if len(s.answers) > 0 {
			answers = protocol.RecordUnknown{}
			for k, v := range s.answers {
				answers[k] = v
			}
		}
		d.home.surfaces.mu.Unlock()
		tiles, err := d.surfaceTiles(profile.ID, s.id)
		if err != nil {
			return nil, err
		}
		return protocol.SurfaceReadResult{
			Surface: s.id,
			Title:   optionalReason(title),
			Plain:   plain,
			Nodes:   nodes,
			Shown:   protocol.Ptr(len(tiles) > 0),
			Answers: answers,
		}, nil

	default:
		return nil, command.Refuse(command.CodeNoTarget, "pass a surface id, <module>/<surface>, or --path <file>")
	}
}

func (d *Daemon) runSurfaceClose(_ context.Context, c command.Caller, a command.SurfaceCloseArgs) (any, error) {
	profile, err := d.surfacesProfile(c)
	if err != nil {
		return nil, err
	}
	s, err := d.lookupSessionSurface(profile.ID, a.Surface)
	if err != nil {
		return nil, err
	}
	d.closeSessionSurface(s)
	return protocol.SurfaceCloseResult{Surface: a.Surface, Closed: true}, nil
}

func (d *Daemon) surfaceTileProfile(c command.Caller, target string) (profiles.Profile, error) {
	if !strings.Contains(target, "/") {
		return d.surfacesProfile(c)
	}
	if !d.on(setting.ModulesEnabled) {
		return profiles.Profile{}, setting.ModulesEnabled.Refusal()
	}
	return d.resolveGardenProfile(c.Session, c.Profile, "")
}

func (d *Daemon) runSurfaceShot(ctx context.Context, c command.Caller, a command.SurfaceShotArgs) (any, error) {
	profile, err := d.surfaceTileProfile(c, a.Surface)
	if err != nil {
		return nil, err
	}
	beside := strings.ReplaceAll(a.Surface, "/", "-") + ".shot.png"
	to, _, err := d.callerPath(ctx, c, callerDestination("to", cmp.Or(a.To, beside)))
	if err != nil {
		return nil, err
	}
	reply, err := d.askSurfaceTile(profile.ID, a.Surface, protocol.TileRequestMessage{Action: protocol.TileActionShot})
	if err != nil {
		return nil, err
	}
	width, height, err := d.saveShot(ctx, to, reply)
	if err != nil {
		return nil, err
	}
	return protocol.SurfaceShotResult{File: to, Width: width, Height: height}, nil
}

func (d *Daemon) runSurfacePress(_ context.Context, c command.Caller, a command.SurfacePressArgs) (any, error) {
	profile, err := d.surfaceTileProfile(c, a.Surface)
	if err != nil {
		return nil, err
	}
	request, err := tilePressRequest(tilePress{keys: a.Keys, hover: a.Hover, at: a.At, from: a.From, to: a.To})
	if err != nil {
		return nil, err
	}
	reply, err := d.askSurfaceTile(profile.ID, a.Surface, request)
	if err != nil {
		return nil, err
	}
	return protocol.SurfacePressResult{Missed: reply.Missed}, nil
}

func (d *Daemon) surfaceTiles(profileID, target string) ([]placedTile, error) {
	tiles, err := d.placedTiles(profileID)
	return slices.DeleteFunc(tiles, func(tile placedTile) bool { return !tileShowsSurface(tile, target) }), err
}

func tileShowsSurface(placed placedTile, target string) bool {
	modName, screenName, isModule := strings.Cut(target, "/")
	switch {
	case isModule && placed.kind == string(layouttree.TileKindModule):
		var tile moduleTile
		return json.Unmarshal([]byte(placed.params), &tile) == nil && tile.Module == modName && tile.Screen == screenName
	case !isModule && placed.kind == string(layouttree.TileKindSurface):
		tile, err := parseSurfaceTileParams(placed.params)
		return err == nil && tile.Surface == target
	}
	return false
}

func (d *Daemon) moduleScreen(profileID, target string) (modules.Screen, error) {
	modName, screenName, _ := strings.Cut(target, "/")
	source, err := d.home.modules.Running(profileID, modName)
	if err != nil {
		return modules.Screen{}, refusedModule(err)
	}
	var names []string
	for _, screen := range source.Manifest.Screens {
		if screen.Name == screenName {
			return screen, nil
		}
		names = append(names, screen.Name)
	}
	return modules.Screen{}, command.Refuse(command.CodeNotFound, "module %s has no screen %s; its screens: %s", modName, screenName, cmp.Or(strings.Join(names, ", "), "none"))
}

func (d *Daemon) noSurfaceTile(profileID, target string) error {
	if !strings.Contains(target, "/") {
		return command.Refuse(command.CodeNotShown, "no tile shows surface %s; open it again with {attn surface open}, passing its file and the id %s", target, target)
	}
	screen, err := d.moduleScreen(profileID, target)
	if err != nil {
		return err
	}
	if !screen.OpensInATile() {
		where := map[modules.Place]string{modules.PlaceTitleBar: "in the title bar", modules.PlaceShelf: "as the title bar's shelf", modules.PlaceChat: "in a chat card"}[screen.Place]
		return command.Refuse(command.CodeNotShown, "%s draws %s, so no tile shows it and attn cannot picture or press it. Check its problems with {attn module show} instead", target, where)
	}
	return command.Refuse(command.CodeNotShown, "no tile shows %s; put it in one with {attn module open}, then try again", target)
}

func (d *Daemon) askSurfaceTile(profileID, target string, request protocol.TileRequestMessage) (protocol.TileResultMessage, error) {
	var none protocol.TileResultMessage
	if strings.Contains(target, "/") {
		if _, err := d.moduleScreen(profileID, target); err != nil {
			return none, err
		}
	} else if _, err := d.lookupSessionSurface(profileID, target); err != nil {
		return none, err
	}
	tiles, err := d.surfaceTiles(profileID, target)
	if err != nil {
		return none, err
	}
	if len(tiles) == 0 {
		return none, d.noSurfaceTile(profileID, target)
	}
	return d.askPlacedTiles(profileID, target, tiles, request)
}

func (d *Daemon) askPlacedTiles(profileID, target string, tiles []placedTile, request protocol.TileRequestMessage) (protocol.TileResultMessage, error) {
	var none protocol.TileResultMessage
	apps := d.profileApps(profileID)
	if len(apps) == 0 {
		return none, command.Refuse(command.CodeNotShown, "no window shows %s: the attn app is not open on this profile. Ask the user to open it, then try again", target)
	}
	var failed error
	var desktops []string
	why := protocol.TileRefusalNotShown
	for _, tile := range tiles {
		if !slices.Contains(desktops, tile.desktop) {
			desktops = append(desktops, tile.desktop)
		}
		for _, app := range apps {
			result, err := d.askTile(app, tile.key, request)
			switch {
			case err != nil:
				failed = err
			case result.Refused != nil:
				if slices.Index(tileRefusals, *result.Refused) > slices.Index(tileRefusals, why) {
					why = *result.Refused
				}
			case !result.Success:
				return result, command.Refuse(command.CodeRefused, "%s", cmp.Or(protocol.Deref(result.Error), "the app could not act on the tile"))
			default:
				return result, nil
			}
		}
	}
	if failed != nil {
		return none, failed
	}
	return none, command.Refuse(command.CodeNotShown, "%s", notDrawn(target, strings.Join(desktops, " and "), why))
}

// tileRefusals puts the reasons in the order in which they say more about a
// tile, because each window that is asked about it gives its own.
var tileRefusals = []protocol.TileRefusal{
	protocol.TileRefusalNotShown,
	protocol.TileRefusalOtherDesktop,
	protocol.TileRefusalWindowHidden,
	protocol.TileRefusalCovered,
	protocol.TileRefusalTerminal,
}

func notDrawn(target, desktops string, why protocol.TileRefusal) string {
	switch why {
	case protocol.TileRefusalOtherDesktop:
		said := fmt.Sprintf("attn draws only the tiles of the desktop the user is on, and %s is on %s", target, desktops)
		if strings.Contains(target, "/") {
			said += ". {attn module open} puts the screen on the user's desktop"
		}
		return said
	case protocol.TileRefusalWindowHidden:
		return fmt.Sprintf("attn's window is hidden, minimized or covered, so it does not draw %s. Try again when the user has the window on screen", target)
	case protocol.TileRefusalCovered:
		return fmt.Sprintf("Home, a panel or a dialog covers the user's desktop in attn's window, so it does not draw %s. Try again when the user is back on the desktop", target)
	case protocol.TileRefusalTerminal:
		return fmt.Sprintf("%s is a terminal out of the user's view, and attn draws a terminal only in view. {attn terminal read} returns its text", target)
	}
	return fmt.Sprintf("no window draws %s now: its tile is on %s. Try again when the user has that desktop on screen", target, desktops)
}
