package daemon

import (
	"cmp"
	"context"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) runViewShot(ctx context.Context, c command.Caller, a command.ViewShotArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	var document tileDocument
	var beside string
	switch {
	case a.View != "":
		view, err := d.namedView(profile.ID, a.View)
		if err != nil {
			return nil, err
		}
		if document, err = d.tileDocumentOf(profile.ID, profiles.ViewParams(view.name)); err != nil {
			return nil, err
		}
		beside = view.name + ".shot.png"
	case a.Path != "":
		path, _, err := d.callerPath(ctx, c, callerFile("path", a.Path))
		if err != nil {
			return nil, err
		}
		document = tileDocument{host: callerHost(ctx), path: path}
		beside = strings.TrimSuffix(path, filepath.Ext(path)) + ".shot.png"
	default:
		return nil, command.Refuse(command.CodeNoTarget, "pass a view's name or a view file's path")
	}
	to, _, err := d.callerPath(ctx, c, callerDestination("to", cmp.Or(a.To, beside)))
	if err != nil {
		return nil, err
	}
	reply, err := d.askViewTile(profile.ID, document, protocol.ViewTileRequestMessage{Action: protocol.ViewTileActionShot})
	if err != nil {
		return nil, err
	}
	width, height, err := d.saveShot(ctx, to, reply)
	if err != nil {
		return nil, err
	}
	return protocol.ViewShotResult{File: to, Width: width, Height: height}, nil
}

func (d *Daemon) runViewPress(ctx context.Context, c command.Caller, a command.ViewPressArgs) (any, error) {
	request, err := viewPressRequest(command.SurfacePressArgs{Keys: a.Keys, Hover: a.Hover, At: a.At, From: a.From, To: a.To})
	if err != nil {
		return nil, err
	}
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	path, _, err := d.callerPath(ctx, c, callerFile("path", a.Path))
	if err != nil {
		return nil, err
	}
	reply, err := d.askViewTile(profile.ID, tileDocument{host: callerHost(ctx), path: path}, request)
	if err != nil {
		return nil, err
	}
	return protocol.ViewPressResult{Missed: reply.Missed}, nil
}

func (d *Daemon) viewTileApp(profileID string, document tileDocument) (*wsClient, desktopTileKey, bool) {
	for _, app := range d.profileApps(profileID) {
		app.arrangementMu.Lock()
		shown := append([]desktopMarkdownTile(nil), app.shownTiles...)
		app.arrangementMu.Unlock()
		for _, tile := range shown {
			if showing, err := d.tileDocumentOf(profileID, tile.params); err == nil && showing == document {
				return app, tile.key, true
			}
		}
	}
	return nil, desktopTileKey{}, false
}

func (d *Daemon) askViewTile(profileID string, document tileDocument, request protocol.ViewTileRequestMessage) (protocol.ViewTileResultMessage, error) {
	notShown := command.Refuse(command.CodeNotShown, "no window shows %s's tile now", document.path)
	app, key, found := d.viewTileApp(profileID, document)
	if !found {
		return protocol.ViewTileResultMessage{}, notShown
	}
	result, err := d.askTile(app, key, request)
	if err != nil {
		return protocol.ViewTileResultMessage{}, err
	}
	switch {
	case result.Refused != nil && *result.Refused == protocol.ViewTileRefusalNotShown:
		return result, notShown
	case result.Refused != nil && *result.Refused == protocol.ViewTileRefusalNeedsScript:
		return result, command.Refuse(command.CodeNeedsScript, "%s has no script: press keys in it instead of a point or a drag", document.path)
	case !result.Success:
		return result, command.Refuse(command.CodeRefused, "%s", cmp.Or(protocol.Deref(result.Error), "the app could not act on the tile"))
	}
	return result, nil
}
