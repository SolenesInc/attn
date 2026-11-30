package daemon

import (
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"slices"
	"sync"
	"time"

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
	key      desktopTileKey
	document tileDocument
}

type heldTileDocument struct {
	version int
	newest  int
	reading bool
	serial  int
	content string
	review  *protocol.ReviewBundle
	view    *protocol.ViewDocument
	answers *protocol.ViewAnswers
	// How each view command a control ran last stands.
	commands []protocol.ViewCommand
	err      error
	// The draft generation an annotation change outside the app reached.
	annotations int
	// The profiles whose windows show it, whose started commands its machine runs.
	profiles []string
	// The kept view it is the view file of, if any.
	kept keptViewKey
}

type deliveredTileFile struct {
	document tileDocument
	serial   int
	// The newest revision of the data sets its view shows.
	dataSets int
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
	case d.desktopTiles.nudge <- struct{}{}:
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
			if leaf.TileKind != string(layouttree.TileKindMarkdown) {
				continue
			}
			if document, err := d.tileDocumentOf(profile.ID, leaf.TileParams); err == nil {
				tiles = append(tiles, desktopMarkdownTile{key: desktopTileKey{desktopID: desktop.ID, tileID: leaf.TileID}, document: document})
			}
		}
	}
	return tiles
}

// arrangementDelivery is what an arrangement carries besides its bytes.
type arrangementDelivery struct {
	shown []desktopMarkdownTile
	// The store read it came from: a client is never sent one older than it already has.
	seq int64
	// Its content without request id: a client already holding it is not sent it again.
	print [sha256.Size]byte
}

type arrangementDelivered struct {
	evicted      bool
	shownChanged bool
}

func (h *wsHub) deliverArrangement(client *wsClient, message outboundMessage, delivery *arrangementDelivery) arrangementDelivered {
	client.arrangementMu.Lock()
	defer client.arrangementMu.Unlock()
	if client.arrangementsHeld > 0 {
		client.arrangementsMissed = true
		return arrangementDelivered{}
	}
	if delivery.seq <= client.arrangementSeq {
		return arrangementDelivered{}
	}
	if delivery.print == client.arrangementPrint {
		client.arrangementSeq = delivery.seq
		return arrangementDelivered{}
	}
	return h.deliverArrangementLocked(client, message, delivery)
}

func (h *wsHub) deliverArrangementLocked(client *wsClient, message outboundMessage, delivery *arrangementDelivery) arrangementDelivered {
	queued, evicted := h.deliver(client, message)
	outcome := arrangementDelivered{evicted: evicted}
	if queued {
		outcome.shownChanged = !slices.Equal(client.shownTiles, delivery.shown)
		client.shownTiles = delivery.shown
		client.arrangementPrint = delivery.print
		client.arrangementSeq = delivery.seq
	}
	return outcome
}

func desktopTileContentMessage(key desktopTileKey, document tileDocument, held *heldTileDocument, view *protocol.ViewDocument) protocol.DesktopTileContentMessage {
	message := protocol.DesktopTileContentMessage{
		Event:     protocol.EventDesktopTileContent,
		DesktopID: key.desktopID,
		TileID:    key.tileID,
		TileKind:  string(layouttree.TileKindMarkdown),
		Path:      document.path,
		Content:   held.content,
		Review:    held.review,
		View:      view,
	}
	if view != nil {
		message.Answers = held.answers
		message.ViewCommands = pruneViewCommands(held.commands, view)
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

// annotationsChanged tells the app showing a document that its annotation
// draft changed without it, so the app reads the draft again.
func (d *Daemon) annotationsChanged(key store.HostPath, generation int) {
	delivery := &d.desktopTiles
	delivery.mu.Lock()
	if held := delivery.documents[tileDocument{host: d.machineFor(key.Host).Outpost(), path: key.Path}]; held != nil && held.serial > 0 {
		held.annotations = generation
		held.serial++
	}
	delivery.mu.Unlock()
	d.nudgeDesktopTileContent()
}

func (d *Daemon) deliverDesktopTileContent() {
	var clients []*wsClient
	if d.wsHub != nil {
		d.wsHub.ForEachClient(func(client *wsClient) { clients = append(clients, client) })
	}
	delivery := &d.desktopTiles
	delivery.mu.Lock()
	defer delivery.mu.Unlock()
	connected := map[*wsClient]bool{}
	shown := map[tileDocument][]string{}
	wanted := map[dataSetKey]bool{}
	shapedViews := map[tileDocument][]*protocol.ViewDocument{}
	unshaped := map[tileDocument]bool{}
	for _, client := range clients {
		connected[client] = true
		d.deliverToClient(client, shown, wanted, shapedViews, unshaped)
	}
	d.dataSets.want(wanted)
	for client := range delivery.delivered {
		if !connected[client] {
			delete(delivery.delivered, client)
		}
	}
	for document, held := range delivery.documents {
		profiles, isShown := shown[document]
		if !isShown {
			delete(delivery.documents, document)
			delivery.signalHostLocked(document.host)
			continue
		}
		if len(held.commands) > 0 && !unshaped[document] && len(shapedViews[document]) > 0 {
			held.commands = pruneViewCommands(held.commands, shapedViews[document]...)
		}
		slices.Sort(profiles)
		if profiles = slices.Compact(profiles); !slices.Equal(profiles, held.profiles) {
			held.profiles = profiles
			delivery.signalHostLocked(document.host)
		}
	}
}

func (d *Daemon) deliverToClient(
	client *wsClient,
	shown map[tileDocument][]string,
	wanted map[dataSetKey]bool,
	shapedViews map[tileDocument][]*protocol.ViewDocument,
	unshaped map[tileDocument]bool,
) {
	delivery := &d.desktopTiles
	client.arrangementMu.Lock()
	defer client.arrangementMu.Unlock()
	delivered := delivery.delivered[client]
	onShown := map[desktopTileKey]bool{}
	for _, tile := range client.shownTiles {
		onShown[tile.key] = true
		shown[tile.document] = append(shown[tile.document], client.selectedProfile())
		held := delivery.documents[tile.document]
		if held == nil {
			held = d.holdTileDocumentLocked(tile.document)
		}
		if held.serial == 0 {
			continue
		}
		profileID := client.selectedProfile()
		for _, key := range viewSourceKeys(held.view, held.kept, profileID) {
			wanted[key] = true
		}
		view, revision, shaped := d.withDataSets(held.view, held.kept, profileID)
		if !shaped {
			unshaped[tile.document] = true
			continue
		}
		if view != nil {
			shapedViews[tile.document] = append(shapedViews[tile.document], view)
		}
		want := deliveredTileFile{document: tile.document, serial: held.serial, dataSets: revision}
		if delivered[tile.key] == want {
			continue
		}
		message := desktopTileContentMessage(tile.key, tile.document, held, view)
		message.Review = d.withCodeNavSetups(tile.document.host, message.Review)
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
	delivery := &d.desktopTiles
	held := &heldTileDocument{}
	if kept, err := d.keptViewOf(document); err != nil {
		d.logf("tile %s: which kept view it is: %v", document.path, err)
	} else {
		held.kept = kept
	}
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
	delivery := &d.desktopTiles
	watcher := &tileWatcher{changed: make(chan struct{}, 1), conn: conn}
	delivery.mu.Lock()
	delivery.watching[host] = watcher
	for document, held := range delivery.documents {
		if document.host == host {
			delivery.documents[document] = &heldTileDocument{serial: held.serial, content: held.content, review: held.review, view: held.view, answers: held.answers, commands: held.commands, err: held.err, annotations: held.annotations, profiles: held.profiles, kept: held.kept}
		}
	}
	delivery.mu.Unlock()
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
		showing := map[string][]string{}
		for document, held := range delivery.documents {
			if document.host == host {
				message.Documents = append(message.Documents, document.path)
				showing[document.path] = held.profiles
			}
		}
		delivery.mu.Unlock()
		message.Started = d.startedViewCommands(host, showing)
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

// startedViewCommands is the commands the user started in the views on host
// that windows show, in the profiles that show each.
func (d *Daemon) startedViewCommands(host string, showing map[string][]string) []protocol.ViewStartedCommand {
	var started []protocol.ViewStartedCommand
	for path, profiles := range showing {
		commands, err := d.store.StartedViewCommands(path, d.machineFor(host).ID(), profiles)
		if err != nil {
			d.logf("started commands of %s: %v", path, err)
			continue
		}
		for _, command := range commands {
			started = append(started, protocol.ViewStartedCommand{Path: path, Line: command.Line, ScriptSHA256: command.ScriptSHA256})
		}
	}
	return started
}

// handleViewStart starts the commands of the view a tile shows, as the tile
// was last sent them, in the profile of the tile's desktop.
func (d *Daemon) handleViewStart(client *wsClient, msg *protocol.ViewStartMessage) {
	if err := d.startView(msg.DesktopID, msg.TileID); err != nil {
		d.logf("view_start %s on %s: %v", msg.TileID, msg.DesktopID, err)
	}
}

func (d *Daemon) startView(desktopID, tileID string) error {
	desktop, err := d.store.GetDesktop(desktopID)
	if err != nil {
		return err
	}
	tile, found := tileLeafByID(desktop.Tree, tileID)
	if !found || tile.TileKind != string(layouttree.TileKindMarkdown) {
		return fmt.Errorf("no markdown tile %s on desktop %s", tileID, desktopID)
	}
	document, err := d.tileDocumentOf(desktop.ProfileID, tile.TileParams)
	if err != nil {
		return err
	}
	delivery := &d.desktopTiles
	delivery.mu.Lock()
	held := delivery.documents[document]
	var commands []store.StartedViewCommand
	if held != nil && held.view != nil {
		for _, command := range held.view.Commands {
			commands = append(commands, store.StartedViewCommand{Line: command.Line, ScriptSHA256: command.ScriptSHA256})
		}
	}
	delivery.mu.Unlock()
	if len(commands) == 0 {
		return fmt.Errorf("the tile shows no view with commands")
	}
	if err := d.store.StartViewCommands(desktop.ProfileID, document.path, d.machineFor(document.host).ID(), commands, time.Now()); err != nil {
		return err
	}
	delivery.mu.Lock()
	delivery.signalHostLocked(document.host)
	delivery.mu.Unlock()
	return nil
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
	delivery := &d.desktopTiles
	delivery.mu.Lock()
	d.failTileDocumentsLocked(host, err)
	delivery.mu.Unlock()
	d.nudgeDesktopTileContent()
}

func (d *Daemon) failTileDocumentsLocked(host string, err error) {
	for document, held := range d.desktopTiles.documents {
		if document.host == host {
			held.content, held.review, held.view, held.commands, held.err = "", nil, nil, nil, err
			held.serial++
		}
	}
}

func (d *Daemon) tileDocumentChanged(ctx context.Context, msg protocol.TileDocumentChangedMessage) (struct{}, error) {
	origin, _ := OriginOf(ctx)
	d.tileDocumentReported(tileDocument{host: origin.Host, path: msg.Path}, msg.Version)
	return struct{}{}, nil
}

func (d *Daemon) tileDocumentReported(document tileDocument, version int) {
	delivery := &d.desktopTiles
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
	if watcher := d.desktopTiles.watching[document.host]; watcher != nil {
		conn = watcher.conn
	}
	d.life.Go("readTileDocument", func() {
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
		var answers *protocol.ViewAnswers
		if answer.View != nil {
			if read, readErr := d.viewAnswers(document); readErr != nil {
				d.logf("view answers of %s: %v", document.path, readErr)
			} else {
				answers = &read
			}
		}
		delivery := &d.desktopTiles
		delivery.mu.Lock()
		held.reading = false
		if delivery.documents[document] == held {
			held.version = max(target, answer.Version)
			held.content, held.review, held.view, held.answers, held.err = answer.Content, answer.Review, answer.View, answers, err
			if answer.View == nil {
				held.commands = nil
			}
			held.serial++
			d.readStaleTileDocumentLocked(document, held)
		}
		delivery.mu.Unlock()
		d.nudgeDesktopTileContent()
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
