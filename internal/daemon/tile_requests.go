package daemon

import (
	"bytes"
	"context"
	"encoding/base64"
	"image/png"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/command"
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

func (d *Daemon) profileApps(profileID string) []*wsClient {
	var apps []*wsClient
	if d.wsHub != nil {
		d.wsHub.ForEachClient(func(client *wsClient) {
			if client.isTrustedAppClient() && client.selectedProfile() == profileID {
				apps = append(apps, client)
			}
		})
	}
	return apps
}

func (d *Daemon) askTile(app *wsClient, key desktopTileKey, request protocol.ViewTileRequestMessage) (protocol.ViewTileResultMessage, error) {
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
	return reply.result, err
}

func (d *Daemon) saveShot(ctx context.Context, to string, reply protocol.ViewTileResultMessage) (width, height int, err error) {
	picture, err := base64.StdEncoding.DecodeString(protocol.Deref(reply.Png))
	if err != nil {
		return 0, 0, command.Refuse(command.CodeBadCapture, "the app's picture is not base64: %v", err)
	}
	size, err := png.DecodeConfig(bytes.NewReader(picture))
	if err != nil {
		return 0, 0, command.Refuse(command.CodeBadCapture, "the app's picture is not a PNG: %v", err)
	}
	write := protocol.ViewShotWriteMessage{Cmd: protocol.CmdViewShotWrite, Path: to, Png: *reply.Png}
	if host := callerHost(ctx); host != "" {
		write.Host = protocol.Ptr(host)
	}
	if _, err := Call[struct{}](ctx, d.router(), write); err != nil {
		return 0, 0, command.Refuse(command.CodeWriteFailed, "write %s: %v", to, err)
	}
	return size.Width, size.Height, nil
}

func (d *Daemon) writeViewShot(_ context.Context, msg protocol.ViewShotWriteMessage) (struct{}, error) {
	picture, err := base64.StdEncoding.DecodeString(msg.Png)
	if err != nil {
		return struct{}{}, err
	}
	return struct{}{}, writePrivateFile(msg.Path, picture)
}

type tilePress struct {
	keys                []string
	hover, at, from, to string
}

func viewPressRequest(a tilePress) (protocol.ViewTileRequestMessage, error) {
	request := protocol.ViewTileRequestMessage{Action: protocol.ViewTileActionPress}
	switch {
	case len(a.keys) > 0:
		for _, raw := range a.keys {
			key, ok := viewKey(raw)
			if !ok {
				return request, command.Refuse(command.CodeUnknownKey, "unknown key %q; keys are %s, or one character, each with an optional Shift+", raw, strings.Join(viewKeyNames, ", "))
			}
			request.Keys = append(request.Keys, key)
		}
	case a.at != "":
		at, err := tilePoint("at", a.at)
		if err != nil {
			return request, err
		}
		request.At = &at
	case a.hover != "":
		hover, err := tilePoint("hover", a.hover)
		if err != nil {
			return request, err
		}
		request.Hover = &hover
	case a.from != "" && a.to != "":
		from, err := tilePoint("from", a.from)
		if err != nil {
			return request, err
		}
		to, err := tilePoint("to", a.to)
		if err != nil {
			return request, err
		}
		request.Drag = &protocol.ViewTileDrag{From: from, To: to}
	case a.from != "" || a.to != "":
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

func (d *Daemon) handleViewTileResult(client *wsClient, msg *protocol.ViewTileResultMessage) {
	if !client.isTrustedAppClient() {
		d.sendCommandError(client, protocol.CmdViewTileResult, "trusted app required")
		return
	}
	d.viewTileRequests.answer(client, msg.RequestID, viewTileReply{result: *msg})
}
