package daemon

import (
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"slices"
	"strings"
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
	key    desktopTileKey
	params string
}

type heldTileDocument struct {
	version       int
	newest        int
	reading       bool
	serial        int
	content       string
	hash          string
	review        *protocol.ReviewBundle
	view          *protocol.ViewDocument
	answers       map[string]*protocol.ViewAnswers
	answerSerial  map[string]int
	startedSerial map[string]int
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
	dataSets      int
	answerSerial  int
	startedSerial int
	err           string
}

type deliveredTileEntry struct {
	file      deliveredTileFile
	params    string
	profileID string
	viewsSeq  int
}

type tileWatcher struct {
	changed chan struct{}
	conn    *bridge.Conn
}

type desktopTileDelivery struct {
	mu        sync.Mutex
	nudge     chan struct{}
	viewsSeq  int
	documents map[tileDocument]*heldTileDocument
	watching  map[string]*tileWatcher
	delivered map[*wsClient]map[desktopTileKey]deliveredTileEntry
}

func newDesktopTileDelivery() desktopTileDelivery {
	return desktopTileDelivery{
		nudge:     make(chan struct{}, 1),
		documents: map[tileDocument]*heldTileDocument{},
		watching:  map[string]*tileWatcher{},
		delivered: map[*wsClient]map[desktopTileKey]deliveredTileEntry{},
	}
}

func (d *Daemon) noteViewsChanged() {
	d.desktopTiles.mu.Lock()
	d.desktopTiles.viewsSeq++
	d.desktopTiles.mu.Unlock()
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
			if leaf.TileKind != string(layouttree.TileKindMarkdown) || strings.TrimSpace(leaf.TileParams) == "" {
				continue
			}
			tiles = append(tiles, desktopMarkdownTile{key: desktopTileKey{desktopID: desktop.ID, tileID: leaf.TileID}, params: leaf.TileParams})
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

func desktopTileContentMessage(key desktopTileKey, document tileDocument, held *heldTileDocument, view *protocol.ViewDocument, answers *protocol.ViewAnswers) protocol.DesktopTileContentMessage {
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
	if held.hash != "" {
		message.Hash = protocol.Ptr(held.hash)
	}
	if view != nil {
		message.Answers = answers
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
	profileID := client.selectedProfile()
	for _, tile := range client.shownPlaces() {
		onShown[tile.key] = true
		prev, hadDelivered := delivered[tile.key]
		var document tileDocument
		var err error
		if hadDelivered && prev.file.err == "" && prev.params == tile.params && prev.profileID == profileID && prev.viewsSeq == delivery.viewsSeq {
			document = prev.file.document
		} else {
			document, err = d.tileDocumentOf(profileID, tile.params)
		}
		if err != nil {
			want := deliveredTileFile{err: err.Error()}
			if hadDelivered && prev.file == want {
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
				delivered = map[desktopTileKey]deliveredTileEntry{}
				delivery.delivered[client] = delivered
			}
			delivered[tile.key] = deliveredTileEntry{file: want, params: tile.params, profileID: profileID, viewsSeq: delivery.viewsSeq}
			continue
		}
		shown[document] = append(shown[document], profileID)
		held := delivery.documents[document]
		if held == nil {
			held = d.holdTileDocumentLocked(document)
		}
		if held.serial == 0 {
			continue
		}
		scopedView := held.view
		var revision int
		if scopedView != nil {
			kept := held.kept.forProfile(profileID)
			for _, key := range viewSourceKeys(scopedView, kept, profileID) {
				wanted[key] = true
			}
			var shaped bool
			scopedView, revision, shaped = d.withDataSets(scopedView, kept, profileID)
			if !shaped {
				unshaped[document] = true
				continue
			}
			shapedViews[document] = append(shapedViews[document], scopedView)
		}
		want := deliveredTileFile{
			document:      document,
			serial:        held.serial,
			dataSets:      revision,
			answerSerial:  held.answerSerial[profileID],
			startedSerial: held.startedSerial[profileID],
		}
		if hadDelivered && prev.file == want {
			if prev.viewsSeq != delivery.viewsSeq || prev.params != tile.params || prev.profileID != profileID {
				prev.params = tile.params
				prev.profileID = profileID
				prev.viewsSeq = delivery.viewsSeq
				delivered[tile.key] = prev
			}
			continue
		}
		var answers *protocol.ViewAnswers
		if scopedView != nil {
			scopedView = d.scopeViewCommands(scopedView, document, profileID)
			scopedView = d.withFollowRefusal(scopedView, held.kept.forProfile(profileID))
			if held.answers == nil || held.answers[profileID] == nil {
				if read, readErr := d.viewAnswers(profileID, document); readErr != nil {
					d.logf("view answers of %s: %v", document.path, readErr)
				} else {
					if held.answers == nil {
						held.answers = map[string]*protocol.ViewAnswers{}
					}
					held.answers[profileID] = &read
				}
			}
			answers = held.answers[profileID]
		}
		message := desktopTileContentMessage(tile.key, document, held, scopedView, answers)
		message.Review = d.withCodeNavSetups(document.host, message.Review)
		if !d.sendToClient(client, message) {
			continue
		}
		if delivered == nil {
			delivered = map[desktopTileKey]deliveredTileEntry{}
			delivery.delivered[client] = delivered
		}
		delivered[tile.key] = deliveredTileEntry{file: want, params: tile.params, profileID: profileID, viewsSeq: delivery.viewsSeq}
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
	delivery.viewsSeq++
	delivery.watching[host] = watcher
	for document, held := range delivery.documents {
		if document.host == host {
			delivery.documents[document] = &heldTileDocument{
				serial:        held.serial,
				content:       held.content,
				hash:          held.hash,
				review:        held.review,
				view:          held.view,
				answers:       held.answers,
				answerSerial:  held.answerSerial,
				startedSerial: held.startedSerial,
				commands:      held.commands,
				err:           held.err,
				annotations:   held.annotations,
				profiles:      held.profiles,
				kept:          held.kept,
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
// that windows show, deduplicated across the profiles that show each.
func (d *Daemon) startedViewCommands(host string, showing map[string][]string) []protocol.ViewStartedCommand {
	machineID := d.machineFor(host).ID()
	var started []protocol.ViewStartedCommand
	for path, profiles := range showing {
		seen := map[protocol.ViewStartedCommand]bool{}
		for _, profileID := range profiles {
			commands, err := d.store.StartedViewCommands(profileID, path, machineID)
			if err != nil {
				d.logf("started commands of %s: %v", path, err)
				continue
			}
			for _, command := range commands {
				entry := protocol.ViewStartedCommand{Path: path, Line: command.Line, ScriptSHA256: command.ScriptSHA256}
				if !seen[entry] {
					seen[entry] = true
					started = append(started, entry)
				}
			}
		}
	}
	return started
}

// scopeViewCommands adjusts view's command states and run= sources to the
// commands profileID itself started on document, so another profile's
// approvals never leak into profileID's tile or view_read.
func (d *Daemon) scopeViewCommands(view *protocol.ViewDocument, document tileDocument, profileID string) *protocol.ViewDocument {
	if view == nil || len(view.Commands) == 0 {
		return view
	}
	started, err := d.store.StartedViewCommands(profileID, document.path, d.machineFor(document.host).ID())
	if err != nil {
		d.logf("started commands of %s for %s: %v", document.path, profileID, err)
		return view
	}
	lines := make([]string, 0, len(view.Commands))
	for _, cmd := range view.Commands {
		lines = append(lines, cmd.Line)
	}
	startedWire := make([]protocol.ViewStartedCommand, 0, len(started))
	for _, s := range started {
		startedWire = append(startedWire, protocol.ViewStartedCommand{Path: document.path, Line: s.Line, ScriptSHA256: s.ScriptSHA256})
	}
	scoped := *view
	scoped.Commands = slices.Clone(view.Commands)
	stateByLine := make(map[string]protocol.ViewRunState, len(scoped.Commands))
	for i := range scoped.Commands {
		cmd := &scoped.Commands[i]
		state, change := profileViewCommandState(*cmd, startedWire, lines)
		cmd.State, cmd.Change = state, change
		stateByLine[cmd.Line] = state
	}
	var dropValues map[string]bool
	scoped.Sources = slices.Clone(view.Sources)
	for i := range scoped.Sources {
		source := &scoped.Sources[i]
		if source.Kind != protocol.ViewSourceKindRun || source.State == protocol.ViewSourceStateUnavailable {
			continue
		}
		state, known := stateByLine[source.ID]
		if !known || state == protocol.ViewRunStateStarted {
			continue
		}
		if state == protocol.ViewRunStateChanged && source.State == protocol.ViewSourceStateOutOfDate {
			continue
		}
		source.State, source.Notice = protocol.ViewSourceStateWaiting, nil
		if dropValues == nil {
			dropValues = map[string]bool{}
		}
		dropValues[source.ID] = true
	}
	if len(dropValues) > 0 {
		keptValues := make([]protocol.ViewValues, 0, len(view.Values))
		for _, v := range view.Values {
			if v.Kind != protocol.ViewSourceKindRun || !dropValues[v.Source] {
				keptValues = append(keptValues, v)
			}
		}
		scoped.Values = keptValues
	}
	return &scoped
}

func profileViewCommandState(cmd protocol.ViewRunCommand, started []protocol.ViewStartedCommand, lines []string) (protocol.ViewRunState, *string) {
	matchedLine := false
	for _, s := range started {
		if s.Line != cmd.Line {
			continue
		}
		if s.ScriptSHA256 == cmd.ScriptSHA256 {
			return protocol.ViewRunStateStarted, nil
		}
		matchedLine = true
	}
	if matchedLine {
		if cmd.State == protocol.ViewRunStateChanged && cmd.Change != nil {
			return protocol.ViewRunStateChanged, cmd.Change
		}
		return protocol.ViewRunStateChanged, protocol.Ptr("changed since you started it")
	}
	if was, replaced := replacedViewLine(started, lines); replaced {
		return protocol.ViewRunStateChanged, protocol.Ptr(fmt.Sprintf("was %q when you started it", was))
	}
	return protocol.ViewRunStateWaiting, nil
}

// handleViewStart starts the commands of the view a tile shows, as the tile
// was last sent them, in the profile of the tile's desktop.
func (d *Daemon) handleViewStart(client *wsClient, msg *protocol.ViewStartMessage) {
	if err := d.startView(client, client.selectedProfile(), msg.DesktopID, msg.TileID); err != nil {
		d.logf("view_start %s on %s: %v", msg.TileID, msg.DesktopID, err)
	}
}

func (d *Daemon) startView(client *wsClient, profileID, desktopID, tileID string) error {
	tile, err := d.shownViewTile(client, profileID, desktopID, tileID)
	if err != nil {
		return err
	}
	document := tile.document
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
	if err := d.store.StartViewCommands(profileID, document.path, d.machineFor(document.host).ID(), commands, time.Now()); err != nil {
		return err
	}
	delivery.mu.Lock()
	if held := delivery.documents[document]; held != nil {
		if held.startedSerial == nil {
			held.startedSerial = map[string]int{}
		}
		held.startedSerial[profileID]++
	}
	delivery.signalHostLocked(document.host)
	delivery.mu.Unlock()
	d.nudgeDesktopTileContent()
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
			held.content, held.hash, held.review, held.view, held.commands, held.err = "", "", nil, nil, nil, err
			held.serial++
		}
	}
}

func (d *Daemon) recordWrittenTileDocument(document tileDocument, content, hash string, version int) {
	if version <= 0 {
		return
	}
	delivery := &d.desktopTiles
	delivery.mu.Lock()
	held := delivery.documents[document]
	notify := false
	if held != nil {
		held.newest = max(held.newest, version)
		if !held.reading && version > held.version {
			held.version = version
			held.content, held.hash, held.review, held.view, held.commands, held.answers, held.err = content, hash, nil, nil, nil, nil, nil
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
		delivery := &d.desktopTiles
		delivery.mu.Lock()
		held.reading = false
		if delivery.documents[document] == held {
			held.version = max(target, answer.Version)
			held.content, held.hash, held.review, held.view, held.answers, held.err = answer.Content, protocol.Deref(answer.Hash), answer.Review, answer.View, nil, err
			if answer.View == nil {
				held.commands = nil
			}
			held.serial++
			d.readStaleTileDocumentLocked(document, held)
		}
		delivery.mu.Unlock()
		if err == nil {
			d.notifyLiveDocKey(docBackingKey(document.host, document.path), answer.Content)
		}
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
