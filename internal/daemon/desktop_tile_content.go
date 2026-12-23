package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type desktopTileKey struct {
	desktopID string
	tileID    string
}

type desktopMarkdownTile struct {
	key    desktopTileKey
	params string
}

type heldTileDocument struct {
	version     int
	newest      int
	reading     bool
	serial      int
	content     string
	hash        string
	review      *protocol.ReviewBundle
	err         error
	annotations int
}

type deliveredTileFile struct {
	document tileDocument
	serial   int
	err      string
}

type tileWatcher struct {
	changed chan struct{}
	conn    *bridge.Conn
}

type desktopTileDelivery struct {
	mu        sync.Mutex
	nudge     chan struct{}
	documents map[tileDocument]*heldTileDocument
	watching  map[string]*tileWatcher
	delivered map[*wsClient]map[desktopTileKey]deliveredTileFile
}

func newDesktopTileDelivery() desktopTileDelivery {
	return desktopTileDelivery{
		nudge:     make(chan struct{}, 1),
		documents: map[tileDocument]*heldTileDocument{},
		watching:  map[string]*tileWatcher{},
		delivered: map[*wsClient]map[desktopTileKey]deliveredTileFile{},
	}
}

func (d *Daemon) nudgeDesktopTileContent() {
	select {
	case d.home.desktopTiles.nudge <- struct{}{}:
	default:
	}
}

func (d *Daemon) markdownTilesOnCurrentDesktop(profile profiles.Profile, desktops []profiles.Desktop) []desktopMarkdownTile {
	var tiles []desktopMarkdownTile
	for _, desktop := range desktops {
		if desktop.ID != profile.CurrentDesktopID {
			continue
		}
		for _, leaf := range layouttree.TileLeaves(desktop.Tree) {
			if leaf.TileKind != string(layouttree.TileKindMarkdown) || strings.TrimSpace(leaf.TileParams) == "" {
				continue
			}
			tiles = append(tiles, desktopMarkdownTile{key: desktopTileKey{desktopID: desktop.ID, tileID: leaf.TileID}, params: leaf.TileParams})
		}
	}
	return tiles
}

type arrangementDelivery struct {
	shown   []desktopMarkdownTile
	cursor  store.ArrangementCursor
	message protocol.ProfileArrangementChangedMessage
	data    []byte
	print   [sha256.Size]byte
}

type arrangementDelivered struct {
	evicted      bool
	shownChanged bool
}

func (h *wsHub) deliverArrangement(client *wsClient, delivery *arrangementDelivery) arrangementDelivered {
	client.arrangementMu.Lock()
	defer client.arrangementMu.Unlock()
	if client.arrangementsHeld > 0 {
		client.arrangementsMissed = true
		return arrangementDelivered{}
	}
	return h.deliverArrangementLocked(client, delivery, "")
}

func (h *wsHub) deliverArrangementLocked(client *wsClient, delivery *arrangementDelivery, requestID string) arrangementDelivered {
	message := delivery.message
	if delivery.cursor.Seq <= client.arrangementCursor.Seq || client.selectedProfile() != message.Profile.ID {
		return arrangementDelivered{}
	}
	message.MovedLeaves = delivery.cursor.MovesSince(client.arrangementCursor)
	if requestID != "" {
		message.RequestID = protocol.Ptr(requestID)
	} else if len(message.MovedLeaves) == 0 && delivery.print == client.arrangementPrint {
		client.arrangementCursor = delivery.cursor
		return arrangementDelivered{}
	}
	data := delivery.data
	if requestID != "" || len(message.MovedLeaves) > 0 {
		var err error
		if data, err = json.Marshal(message); err != nil {
			h.logf("arrangement: encoding profile %s: %v", message.Profile.ID, err)
			return arrangementDelivered{}
		}
	}
	queued, evicted := h.deliver(client, outboundMessage{kind: messageKindText, payload: data})
	outcome := arrangementDelivered{evicted: evicted}
	if queued {
		outcome.shownChanged = !slices.Equal(client.shownTiles, delivery.shown)
		client.shownTiles = delivery.shown
		client.arrangementPrint = delivery.print
		client.arrangementCursor = delivery.cursor
	}
	return outcome
}

func desktopTileContentMessage(key desktopTileKey, document tileDocument, held *heldTileDocument) protocol.DesktopTileContentMessage {
	message := protocol.DesktopTileContentMessage{
		Event:     protocol.EventDesktopTileContent,
		DesktopID: key.desktopID,
		TileID:    key.tileID,
		TileKind:  string(layouttree.TileKindMarkdown),
		Path:      document.path,
		Content:   held.content,
		Review:    held.review,
	}
	if held.hash != "" {
		message.Hash = protocol.Ptr(held.hash)
	}
	if document.host != "" {
		message.Host = protocol.Ptr(document.host)
	}
	if held.err != nil {
		message.Error = protocol.Ptr(held.err.Error())
	}
	if held.annotations > 0 {
		message.AnnotationsGeneration = protocol.Ptr(held.annotations)
	}
	return message
}

func (d *Daemon) annotationsChanged(key store.HostPath, generation int) {
	delivery := &d.home.desktopTiles
	delivery.mu.Lock()
	if held := delivery.documents[tileDocument{host: d.machineFor(key.Host).Outpost(), path: key.Path}]; held != nil && held.serial > 0 {
		held.annotations = generation
		held.serial++
	}
	delivery.mu.Unlock()
	d.nudgeDesktopTileContent()
}

func (d *Daemon) deliverDesktopTileContent() {
	delivery := &d.home.desktopTiles
	delivery.mu.Lock()
	defer delivery.mu.Unlock()
	var clients []*wsClient
	if d.wsHub != nil {
		d.wsHub.ForEachClient(func(client *wsClient) { clients = append(clients, client) })
	}
	connected := map[*wsClient]bool{}
	shown := map[tileDocument]bool{}
	for _, client := range clients {
		connected[client] = true
		d.deliverToClient(client, shown)
	}
	for client := range delivery.delivered {
		if !connected[client] {
			delete(delivery.delivered, client)
		}
	}
	for document := range delivery.documents {
		if !shown[document] {
			delete(delivery.documents, document)
			delivery.signalHostLocked(document.host)
		}
	}
}

func (d *Daemon) deliverToClient(client *wsClient, shown map[tileDocument]bool) {
	delivery := &d.home.desktopTiles
	client.arrangementMu.Lock()
	defer client.arrangementMu.Unlock()
	delivered := delivery.delivered[client]
	onShown := map[desktopTileKey]bool{}
	for _, tile := range client.shownTiles {
		onShown[tile.key] = true
		prev, hadDelivered := delivered[tile.key]
		document, err := d.markdownTileDocument(tile.params)
		if err != nil {
			want := deliveredTileFile{err: err.Error()}
			if hadDelivered && prev == want {
				continue
			}
			message := protocol.DesktopTileContentMessage{
				Event:     protocol.EventDesktopTileContent,
				DesktopID: tile.key.desktopID,
				TileID:    tile.key.tileID,
				TileKind:  string(layouttree.TileKindMarkdown),
				Error:     protocol.Ptr(err.Error()),
			}
			if !d.sendToClient(client, message) {
				continue
			}
			if delivered == nil {
				delivered = map[desktopTileKey]deliveredTileFile{}
				delivery.delivered[client] = delivered
			}
			delivered[tile.key] = want
			continue
		}
		shown[document] = true
		held := delivery.documents[document]
		if held == nil {
			held = d.holdTileDocumentLocked(document)
		}
		if held.serial == 0 {
			continue
		}
		want := deliveredTileFile{document: document, serial: held.serial}
		if hadDelivered && prev == want {
			continue
		}
		message := desktopTileContentMessage(tile.key, document, held)
		message.Review = d.withCodeNavSetups(document.host, message.Review)
		if !d.sendToClient(client, message) {
			continue
		}
		if delivered == nil {
			delivered = map[desktopTileKey]deliveredTileFile{}
			delivery.delivered[client] = delivered
		}
		delivered[tile.key] = want
	}
	for key := range delivered {
		if !onShown[key] {
			delete(delivered, key)
		}
	}
}

func (d *Daemon) holdTileDocumentLocked(document tileDocument) *heldTileDocument {
	delivery := &d.home.desktopTiles
	held := &heldTileDocument{}
	delivery.documents[document] = held
	delivery.signalHostLocked(document.host)
	if _, watched := delivery.watching[document.host]; !watched && document.host != "" {
		if _, _, err := d.outpostConn(document.host); err != nil {
			held.err = err
			held.serial++
		}
	}
	return held
}

func (delivery *desktopTileDelivery) signalHostLocked(host string) {
	watcher := delivery.watching[host]
	if watcher == nil {
		return
	}
	select {
	case watcher.changed <- struct{}{}:
	default:
	}
}

func (d *Daemon) keepTileDocumentsWatched(ctx context.Context, host string, conn *bridge.Conn) {
	delivery := &d.home.desktopTiles
	watcher := &tileWatcher{changed: make(chan struct{}, 1), conn: conn}
	delivery.mu.Lock()
	delivery.watching[host] = watcher
	for document, held := range delivery.documents {
		if document.host == host {
			delivery.documents[document] = &heldTileDocument{
				serial:      held.serial,
				content:     held.content,
				hash:        held.hash,
				review:      held.review,
				err:         held.err,
				annotations: held.annotations,
			}
		}
	}
	delivery.mu.Unlock()
	d.nudgeDesktopTileContent()
	defer func() {
		delivery.mu.Lock()
		if delivery.watching[host] == watcher {
			delete(delivery.watching, host)
			if host != "" && d.life.Context().Err() == nil {
				d.failTileDocumentsLocked(host, fmt.Errorf("%s is unreachable", d.outpostName(host)))
			}
		}
		delivery.mu.Unlock()
		d.nudgeDesktopTileContent()
	}()
	for {
		delivery.mu.Lock()
		message := protocol.TileDocumentsWatchMessage{Cmd: protocol.CmdTileDocumentsWatch, Documents: []string{}}
		for document := range delivery.documents {
			if document.host == host {
				message.Documents = append(message.Documents, document.path)
			}
		}
		delivery.mu.Unlock()
		if host != "" {
			message.Host = protocol.Ptr(host)
		}
		answer, err := callTileDocuments[protocol.TileDocumentVersions](ctx, d, conn, message)
		if ctx.Err() != nil {
			return
		}
		if err != nil {
			d.logf("tile documents on %q: %v", host, err)
			d.failTileDocuments(host, d.tileDocumentError(host, err))
		}
		for _, document := range answer.Documents {
			d.tileDocumentReported(tileDocument{host: host, path: document.Path}, document.Version)
		}
		select {
		case <-watcher.changed:
		case <-ctx.Done():
			return
		}
	}
}

func callTileDocuments[R any](ctx context.Context, d *Daemon, conn *bridge.Conn, msg protocol.Placed) (R, error) {
	if conn == nil {
		return Call[R](ctx, d.router(), msg)
	}
	var answer R
	err := conn.Call(ctx, bridgeCall, msg, &answer)
	return answer, terminalBridgeError(err)
}

func (d *Daemon) failTileDocuments(host string, err error) {
	delivery := &d.home.desktopTiles
	delivery.mu.Lock()
	d.failTileDocumentsLocked(host, err)
	delivery.mu.Unlock()
	d.nudgeDesktopTileContent()
}

func (d *Daemon) failTileDocumentsLocked(host string, err error) {
	for document, held := range d.home.desktopTiles.documents {
		if document.host == host {
			held.content, held.hash, held.review, held.err = "", "", nil, err
			held.serial++
		}
	}
}

func (d *Daemon) recordWrittenTileDocument(document tileDocument, content, hash string, version int) {
	if version <= 0 {
		return
	}
	delivery := &d.home.desktopTiles
	delivery.mu.Lock()
	held := delivery.documents[document]
	notify := false
	if held != nil {
		held.newest = max(held.newest, version)
		if !held.reading && version > held.version {
			held.version = version
			held.content, held.hash, held.review, held.err = content, hash, nil, nil
			held.serial++
			notify = true
		}
	}
	delivery.mu.Unlock()
	if notify {
		d.nudgeDesktopTileContent()
	}
}

func (d *Daemon) tileDocumentChanged(ctx context.Context, msg protocol.TileDocumentChangedMessage) (struct{}, error) {
	origin, _ := OriginOf(ctx)
	d.tileDocumentReported(tileDocument{host: origin.Host, path: msg.Path}, msg.Version)
	return struct{}{}, nil
}

func (d *Daemon) tileDocumentReported(document tileDocument, version int) {
	delivery := &d.home.desktopTiles
	delivery.mu.Lock()
	defer delivery.mu.Unlock()
	held := delivery.documents[document]
	if held == nil {
		return
	}
	held.newest = max(held.newest, version)
	d.readStaleTileDocumentLocked(document, held)
}

func (d *Daemon) readStaleTileDocumentLocked(document tileDocument, held *heldTileDocument) {
	if held.reading || held.newest <= held.version {
		return
	}
	held.reading = true
	target := held.newest
	var conn *bridge.Conn
	if watcher := d.home.desktopTiles.watching[document.host]; watcher != nil {
		conn = watcher.conn
	}
	d.goHeld("readTileDocument", func(context.Context) {
		message := protocol.TileDocumentReadMessage{Cmd: protocol.CmdTileDocumentRead, Path: document.path}
		if document.host != "" {
			message.Host = protocol.Ptr(document.host)
		}
		answer, err := callTileDocuments[protocol.TileDocument](d.life.Context(), d, conn, message)
		if err != nil {
			err = d.tileDocumentError(document.host, err)
		} else if answer.Error != nil {
			err = errors.New(*answer.Error)
		}
		delivery := &d.home.desktopTiles
		delivery.mu.Lock()
		held.reading = false
		if delivery.documents[document] == held {
			held.version = max(target, answer.Version)
			held.content, held.hash, held.review, held.err = answer.Content, protocol.Deref(answer.Hash), answer.Review, err
			held.serial++
			d.readStaleTileDocumentLocked(document, held)
		}
		delivery.mu.Unlock()
		if err == nil {
			d.notifyLiveDocKey(docBackingKey(document.host, document.path), answer.Content)
		}
		d.deliverDesktopTileContent()
	})
}

func (d *Daemon) tileDocumentError(host string, err error) error {
	if host == "" {
		return err
	}
	name := d.outpostName(host)
	if rejected := (*bridge.CallRejected)(nil); errors.As(err, &rejected) {
		return fmt.Errorf("%s: %s", name, rejected.Reason)
	}
	return err
}
