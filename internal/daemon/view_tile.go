package daemon

import (
	"bytes"
	"cmp"
	"context"
	"encoding/base64"
	"image/png"
	"path/filepath"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

// viewTileTimeout bounds how long a shot or a press waits for the app. A shot
// waits for the app's next frame (16 ms at 60 Hz) and a press for one turn of
// its loop; 10 s is past both, and under pi-mcp's 30 s tool-call limit, the
// shortest of the harnesses that call attn's tools.
const viewTileTimeout = 10 * time.Second

type viewTileReply struct {
	result protocol.ViewTileResultMessage
	err    error
}

var viewTileAppGone = viewTileReply{err: command.Refuse(command.CodeAppUnavailable, "the attn app disconnected")}

var viewKeyNames = []string{"Up", "Down", "Left", "Right", "Enter", "Escape", "Home", "End", "PageUp", "PageDown", "Backspace", "Delete", "Space"}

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
	return protocol.ViewShotResult{File: to, Width: size.Width, Height: size.Height}, nil
}

func (d *Daemon) writeViewShot(_ context.Context, msg protocol.ViewShotWriteMessage) (struct{}, error) {
	picture, err := base64.StdEncoding.DecodeString(msg.Png)
	if err != nil {
		return struct{}{}, err
	}
	return struct{}{}, writePrivateFile(msg.Path, picture)
}

func (d *Daemon) runViewPress(ctx context.Context, c command.Caller, a command.ViewPressArgs) (any, error) {
	request, err := viewPressRequest(a)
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

func viewPressRequest(a command.ViewPressArgs) (protocol.ViewTileRequestMessage, error) {
	request := protocol.ViewTileRequestMessage{Action: protocol.ViewTileActionPress}
	switch {
	case len(a.Keys) > 0:
		for _, raw := range a.Keys {
			key, ok := viewKey(raw)
			if !ok {
				return request, command.Refuse(command.CodeUnknownKey, "unknown key %q; keys are %s, or one character, each with an optional Shift+", raw, strings.Join(viewKeyNames, ", "))
			}
			request.Keys = append(request.Keys, key)
		}
	case a.At != "":
		at, err := tilePoint("at", a.At)
		if err != nil {
			return request, err
		}
		request.At = &at
	case a.Hover != "":
		hover, err := tilePoint("hover", a.Hover)
		if err != nil {
			return request, err
		}
		request.Hover = &hover
	case a.From != "" && a.To != "":
		from, err := tilePoint("from", a.From)
		if err != nil {
			return request, err
		}
		to, err := tilePoint("to", a.To)
		if err != nil {
			return request, err
		}
		request.Drag = &protocol.ViewTileDrag{From: from, To: to}
	case a.From != "" || a.To != "":
		return request, command.Usage("a drag needs both {from} and {to}")
	default:
		return request, command.Usage("pass {keys}, {at}, {hover}, or {from} and {to}")
	}
	return request, nil
}

func viewKey(raw string) (string, bool) {
	name, shift := raw, ""
	if prefix, rest, found := strings.Cut(raw, "+"); found && strings.EqualFold(prefix, "shift") && rest != "" {
		name, shift = rest, "Shift+"
	}
	if utf8.RuneCountInString(name) == 1 {
		return shift + name, true
	}
	for _, known := range viewKeyNames {
		if strings.EqualFold(known, name) {
			return shift + known, true
		}
	}
	return "", false
}

func tilePoint(arg, raw string) (protocol.ViewTilePoint, error) {
	xs, ys, found := strings.Cut(raw, ",")
	x, errX := strconv.ParseFloat(strings.TrimSpace(xs), 64)
	y, errY := strconv.ParseFloat(strings.TrimSpace(ys), 64)
	if !found || errX != nil || errY != nil {
		return protocol.ViewTilePoint{}, command.Usage("{%s} %q is not a point; write it as x,y, such as 120,80", arg, raw)
	}
	return protocol.ViewTilePoint{X: x, Y: y}, nil
}

// viewTileApp is the app that shows document on a desktop of profileID, and
// where.
func (d *Daemon) viewTileApp(profileID string, document tileDocument) (*wsClient, desktopTileKey, bool) {
	var apps []*wsClient
	if d.wsHub != nil {
		d.wsHub.ForEachClient(func(client *wsClient) {
			if client.isTrustedAppClient() && client.selectedProfile() == profileID {
				apps = append(apps, client)
			}
		})
	}
	for _, app := range apps {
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
	request.Event = protocol.EventViewTileRequest
	request.DesktopID, request.TileID = key.desktopID, key.tileID
	reply, err := d.viewTileRequests.ask(app, viewTileTimeout, func(requestID string) bool {
		request.RequestID = requestID
		return d.sendToClient(app, request)
	}, viewTileReply{err: command.Refuse(command.CodeAppUnavailable, "the attn app is unavailable")},
		viewTileReply{err: command.Refuse(command.CodeAppUnavailable, "the attn app did not answer within %s; a covered or minimized window draws nothing. Ask the user to show the tile, then try again", viewTileTimeout)})
	if err == nil {
		err = reply.err
	}
	if err != nil {
		return protocol.ViewTileResultMessage{}, err
	}
	result := reply.result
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

func (d *Daemon) handleViewTileResult(client *wsClient, msg *protocol.ViewTileResultMessage) {
	if !client.isTrustedAppClient() {
		d.sendCommandError(client, protocol.CmdViewTileResult, "trusted app required")
		return
	}
	d.viewTileRequests.answer(client, msg.RequestID, viewTileReply{result: *msg})
}
