package daemon

import (
	"bytes"
	"cmp"
	"context"
	"encoding/base64"
	"encoding/json"
	"image/png"
	"path/filepath"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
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
	read := protocol.TileDocumentReadMessage{Cmd: protocol.CmdTileDocumentRead, Path: path}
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
			tileID:    "tile-surface-" + id,
			tree:      surface.Load(nil),
		}
		d.home.surfaces.byID[id] = s
	}
	refused := surface.ApplyFrames(s.tree, frames)
	s.tree.ResolveMedia(filepath.Dir(path))
	changes := s.tree.Changes(s.id)
	s.tree.Commit()
	nodeCount := s.tree.Count()
	tileID := s.tileID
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
		read := protocol.TileDocumentReadMessage{Cmd: protocol.CmdTileDocumentRead, Path: path}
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
		_, _, shown := d.surfaceTileTarget(profile.ID, s.id)
		return protocol.SurfaceReadResult{
			Surface: s.id,
			Title:   optionalReason(title),
			Plain:   plain,
			Nodes:   nodes,
			Shown:   protocol.Ptr(shown),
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

func (d *Daemon) runSurfaceShot(ctx context.Context, c command.Caller, a command.SurfaceShotArgs) (any, error) {
	profile, err := d.surfacesProfile(c)
	if err != nil {
		return nil, err
	}
	beside := strings.ReplaceAll(a.Surface, "/", "-") + ".shot.png"
	to, _, err := d.callerPath(ctx, c, callerDestination("to", cmp.Or(a.To, beside)))
	if err != nil {
		return nil, err
	}
	reply, err := d.askSurfaceTile(profile.ID, a.Surface, protocol.ViewTileRequestMessage{Action: protocol.ViewTileActionShot})
	if err != nil {
		return nil, err
	}
	picture, err := base64.StdEncoding.DecodeString(protocol.Deref(reply.Png))
	if err != nil {
		return nil, command.Refuse(command.CodeBadCapture, "the app's picture is not base64: %v", err)
	}
	size, err := png.DecodeConfig(bytes.NewReader(picture))
	if err != nil {
		return nil, command.Refuse(command.CodeBadCapture, "the app's picture is not a PNG: %v", err)
	}
	write := protocol.ViewShotWriteMessage{Cmd: protocol.CmdViewShotWrite, Path: to, Png: *reply.Png}
	if host := callerHost(ctx); host != "" {
		write.Host = protocol.Ptr(host)
	}
	if _, err := Call[struct{}](ctx, d.router(), write); err != nil {
		return nil, command.Refuse(command.CodeWriteFailed, "write %s: %v", to, err)
	}
	return protocol.SurfaceShotResult{File: to, Width: size.Width, Height: size.Height}, nil
}

func (d *Daemon) runSurfacePress(_ context.Context, c command.Caller, a command.SurfacePressArgs) (any, error) {
	profile, err := d.surfacesProfile(c)
	if err != nil {
		return nil, err
	}
	request, err := viewPressRequest(command.ViewPressArgs{
		Keys:  a.Keys,
		Hover: a.Hover,
		At:    a.At,
		From:  a.From,
		To:    a.To,
	})
	if err != nil {
		return nil, err
	}
	reply, err := d.askSurfaceTile(profile.ID, a.Surface, request)
	if err != nil {
		return nil, err
	}
	return protocol.SurfacePressResult{Missed: reply.Missed}, nil
}

func (d *Daemon) surfaceTileTarget(profileID, target string) (desktopTileKey, bool, bool) {
	_, desktops, err := d.profileStore(profileID).Arrangement()
	if err != nil {
		return desktopTileKey{}, false, false
	}
	modName, screenName, isModule := strings.Cut(target, "/")
	for _, desktop := range desktops {
		for _, leaf := range layouttree.TileLeaves(desktop.Tree) {
			if isModule && leaf.TileKind == string(layouttree.TileKindModule) {
				var mt moduleTile
				if json.Unmarshal([]byte(leaf.TileParams), &mt) == nil && mt.Module == modName && mt.Screen == screenName {
					return desktopTileKey{desktopID: desktop.ID, tileID: leaf.TileID}, true, true
				}
			}
			if !isModule && leaf.TileKind == string(layouttree.TileKindSurface) {
				if st, err := parseSurfaceTileParams(leaf.TileParams); err == nil && st.Surface == target {
					return desktopTileKey{desktopID: desktop.ID, tileID: leaf.TileID}, true, true
				}
			}
		}
	}
	return desktopTileKey{}, false, false
}

func (d *Daemon) askSurfaceTile(profileID, target string, request protocol.ViewTileRequestMessage) (protocol.ViewTileResultMessage, error) {
	if !strings.Contains(target, "/") {
		if _, err := d.lookupSessionSurface(profileID, target); err != nil {
			return protocol.ViewTileResultMessage{}, err
		}
	}
	key, found, _ := d.surfaceTileTarget(profileID, target)
	notShown := command.Refuse(command.CodeNotShown, "no window shows surface %s now", target)
	if !found {
		return protocol.ViewTileResultMessage{}, notShown
	}
	var apps []*wsClient
	if d.wsHub != nil {
		d.wsHub.ForEachClient(func(client *wsClient) {
			if client.isTrustedAppClient() && client.selectedProfile() == profileID {
				apps = append(apps, client)
			}
		})
	}
	if len(apps) == 0 {
		return protocol.ViewTileResultMessage{}, notShown
	}
	request.Event = protocol.EventViewTileRequest
	request.DesktopID, request.TileID = key.desktopID, key.tileID
	var lastErr error
	for _, app := range apps {
		reply, err := d.viewTileRequests.ask(app, viewTileTimeout, func(requestID string) bool {
			request.RequestID = requestID
			return d.sendToClient(app, request)
		}, viewTileReply{err: command.Refuse(command.CodeAppUnavailable, "the attn app is unavailable")},
			viewTileReply{err: command.Refuse(command.CodeAppUnavailable, "the attn app did not answer within %s; a covered or minimized window draws nothing. Ask the user to show the tile, then try again", viewTileTimeout)})
		if err == nil {
			err = reply.err
		}
		if err != nil {
			lastErr = err
			continue
		}
		result := reply.result
		if result.Refused != nil && *result.Refused == protocol.ViewTileRefusalNotShown {
			lastErr = notShown
			continue
		}
		if !result.Success {
			return result, command.Refuse(command.CodeRefused, "%s", cmp.Or(protocol.Deref(result.Error), "the app could not act on the tile"))
		}
		return result, nil
	}
	if lastErr != nil {
		return protocol.ViewTileResultMessage{}, lastErr
	}
	return protocol.ViewTileResultMessage{}, notShown
}
