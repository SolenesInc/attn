package daemon

import (
	"path/filepath"

	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) handleAsksViewShow(client *wsClient, msg *protocol.AsksViewShowMessage) {
	var shown *desktopMarkdownTile
	if tile := protocol.Deref(msg.TileID); tile != "" && protocol.Deref(msg.Path) != "" {
		document := tileDocument{path: filepath.Clean(protocol.Deref(msg.Path))}
		if host := protocol.Deref(msg.Host); host != "" {
			document.host = d.machineFor(host).Outpost()
		}
		shown = &desktopMarkdownTile{
			key:    desktopTileKey{desktopID: protocol.Deref(msg.DesktopID), tileID: tile},
			params: d.wireTileParams(document),
		}
	}
	client.arrangementMu.Lock()
	client.asksView = shown
	client.arrangementMu.Unlock()
	d.nudgeDesktopTileContent()
}

func (c *wsClient) shownPlaces() []desktopMarkdownTile {
	if c.asksView == nil {
		return c.shownTiles
	}
	return append(append([]desktopMarkdownTile(nil), c.shownTiles...), *c.asksView)
}

func (c *wsClient) asksViewAt(key desktopTileKey) (desktopMarkdownTile, bool) {
	c.arrangementMu.Lock()
	defer c.arrangementMu.Unlock()
	if c.asksView == nil || c.asksView.key != key {
		return desktopMarkdownTile{}, false
	}
	return *c.asksView, true
}
