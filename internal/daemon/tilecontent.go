package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/views"
	"github.com/victorarias/attn/internal/who"
)

const seedTileIDPrefix = "tile-seed-"

type tileDocument struct {
	host string
	path string
}

type locatedTileDocument struct {
	Host string `json:"host,omitempty"`
	Path string `json:"path"`
	Mode string `json:"mode,omitempty"`
}

const (
	markdownModeRead = string(protocol.MarkdownTileModeRead)
	markdownModeEdit = string(protocol.MarkdownTileModeEdit)
)

func normalizeMarkdownTileMode(mode string) (string, error) {
	switch strings.TrimSpace(mode) {
	case "", markdownModeRead:
		return "", nil
	case markdownModeEdit:
		return markdownModeEdit, nil
	default:
		return "", fmt.Errorf("markdown tile mode %q must be read or edit", mode)
	}
}

func (d *Daemon) parseMarkdownTileParams(params string) (tileDocument, string, error) {
	params = strings.TrimSpace(params)
	if params == "" {
		return tileDocument{}, "", fmt.Errorf("a markdown tile needs the path of its file in tile_params")
	}
	if !strings.HasPrefix(params, "{") {
		return tileDocument{path: params}, "", nil
	}
	var located locatedTileDocument
	if err := json.Unmarshal([]byte(params), &located); err != nil || located.Path == "" {
		return tileDocument{}, "", fmt.Errorf("markdown tile_params %s are neither a path nor {\"path\", ...}", params)
	}
	mode, err := normalizeMarkdownTileMode(located.Mode)
	if err != nil {
		return tileDocument{}, "", err
	}
	host := ""
	if located.Host != "" {
		host = d.machineFor(located.Host).Outpost()
	}
	return tileDocument{host: host, path: located.Path}, mode, nil
}

func (d *Daemon) markdownTileDocument(params string) (tileDocument, error) {
	doc, _, err := d.parseMarkdownTileParams(params)
	return doc, err
}

// tileDocumentOf is where the markdown tile with params on a desktop of the
// profile reads its document: its file, or the folder of the kept view it names.
func (d *Daemon) tileDocumentOf(profileID, params string) (tileDocument, error) {
	if view, named := profiles.ViewNamed(params); named {
		if views.BuiltIn(view) {
			return d.builtInViewDocument(profileID, view)
		}
		if d.hasPluginView(view) {
			return d.pluginViewDocument(profileID, view)
		}
		return d.keptViewDocument(profileID, view)
	}
	return d.markdownTileDocument(params)
}

func (d *Daemon) storedTileParamsWithMode(document tileDocument, mode string) string {
	if mode != markdownModeEdit {
		mode = ""
	}
	encoded, _ := json.Marshal(locatedTileDocument{Host: d.machineFor(document.host).ID(), Path: document.path, Mode: mode})
	return string(encoded)
}

func (d *Daemon) wireTileParamsWithMode(document tileDocument, mode string) string {
	if document.host == "" {
		if mode == markdownModeEdit {
			encoded, _ := json.Marshal(locatedTileDocument{Path: document.path, Mode: markdownModeEdit})
			return string(encoded)
		}
		return document.path
	}
	return d.storedTileParamsWithMode(document, mode)
}

func (d *Daemon) markdownTileID(document tileDocument) string {
	return layouttree.MarkdownTileID(d.machineFor(document.host).ID(), document.path)
}

func (d *Daemon) flushLiveDocForDocument(profileID string, document tileDocument) {
	if document.host != "" || !strings.EqualFold(filepath.Ext(document.path), ".md") {
		return
	}
	root, err := d.notebookRoot(profileID)
	if err != nil {
		return
	}
	rel, err := filepath.Rel(root, document.path)
	if err != nil || rel == "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return
	}
	d.withOpenLiveDoc(root, filepath.ToSlash(rel), func(ld *liveDoc) {
		ld.writeOutNow()
	})
}

func (d *Daemon) bumpLocalTileDocument(document tileDocument) {
	if document.host != "" {
		return
	}
	if changed := d.tileDocuments.bump([]string{document.path}); len(changed) > 0 {
		d.reportTileDocuments(changed)
	}
}

func (d *Daemon) cachedMarkdownEditCheck(document tileDocument) (bool, error) {
	d.desktopTiles.mu.Lock()
	held := d.desktopTiles.documents[document]
	cached := held != nil && held.serial > 0 && held.err == nil
	blocked := cached && (held.review != nil || held.view != nil)
	d.desktopTiles.mu.Unlock()
	if !cached {
		return false, nil
	}
	if blocked {
		return true, profiles.Errorf(profiles.CodeInvalid, "a review document or view cannot open in edit mode")
	}
	return true, nil
}

func (d *Daemon) checkMarkdownEditAllowed(document tileDocument) error {
	if cached, err := d.cachedMarkdownEditCheck(document); cached {
		return err
	}
	if d.router() == nil {
		return nil
	}
	read := protocol.TileDocumentReadMessage{
		Cmd:  protocol.CmdTileDocumentRead,
		Path: document.path,
	}
	var (
		opened protocol.TileDocument
		err    error
	)
	if document.host != "" {
		read.Host = protocol.Ptr(document.host)
		opened, err = callMachine[protocol.TileDocument](d, d.life.Context(), read)
		if err != nil {
			return profiles.Errorf(profiles.CodeUnavailable, "%v", d.tileDocumentError(document.host, err))
		}
		if opened.Error != nil {
			return profiles.Errorf(profiles.CodeUnavailable, "%s", *opened.Error)
		}
	} else {
		opened, err = Call[protocol.TileDocument](d.life.Context(), d.router(), read)
		if err != nil {
			return nil
		}
	}
	if opened.Review != nil || opened.View != nil {
		return profiles.Errorf(profiles.CodeInvalid, "a review document or view cannot open in edit mode")
	}
	return nil
}

func seedTileIDForID(seedID string) string {
	return seedTileIDPrefix + seedID
}

const markdownPollInterval = 750 * time.Millisecond

const markdownHashPollInterval = 5 * time.Second

const maxMarkdownBytes = 1 << 20

type tileContentSig struct {
	mod           int64
	size          int64
	hash          [sha256.Size]byte
	hasHash       bool
	missing       bool
	hashCheckedAt time.Time
}

func readMarkdownFile(path string) (string, error) {
	if strings.TrimSpace(path) == "" {
		return "", fmt.Errorf("no file is associated with this tile")
	}
	file, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		if os.IsNotExist(err) {
			return "", fmt.Errorf("file not found: %s", path)
		}
		return "", err
	}
	defer file.Close()

	info, err := file.Stat()
	if err != nil {
		return "", err
	}
	if !info.Mode().IsRegular() {
		return "", fmt.Errorf("not a regular file: %s", path)
	}
	if info.Size() > maxMarkdownBytes {
		return "", fmt.Errorf("file is too large to preview (%d bytes, max %d)", info.Size(), maxMarkdownBytes)
	}
	data, err := io.ReadAll(io.LimitReader(file, maxMarkdownBytes+1))
	if err != nil {
		return "", err
	}
	if len(data) > maxMarkdownBytes {
		return "", fmt.Errorf("file is too large to preview (more than %d bytes)", maxMarkdownBytes)
	}
	return string(data), nil
}

func statSig(path string) tileContentSig {
	info, err := os.Stat(path)
	if err != nil {
		return tileContentSig{missing: true}
	}
	return tileContentSig{mod: info.ModTime().UnixNano(), size: info.Size()}
}

func refreshTileContentHash(path string, sig tileContentSig, now time.Time) tileContentSig {
	content, err := readMarkdownFile(path)
	if err == nil {
		sig.hash = sha256.Sum256([]byte(content))
		sig.hasHash = true
	}
	sig.hashCheckedAt = now
	return sig
}

func observeTileContent(path string, sig tileContentSig, now time.Time) (tileContentSig, bool) {
	current := statSig(path)
	if current.mod != sig.mod || current.size != sig.size || current.missing != sig.missing {
		return refreshTileContentHash(path, current, now), true
	}
	if now.Sub(sig.hashCheckedAt) < markdownHashPollInterval {
		return sig, false
	}
	next := refreshTileContentHash(path, current, now)
	return next, next.hasHash != sig.hasHash || next.hash != sig.hash
}

// openedDocument is what whoever opened a document hears beside the tile: the
// problems `attn review check` would report for a review document or a view,
// and the commands a view waits for the user to start.
type openedDocument struct {
	problems []protocol.ReviewProblem
	commands []protocol.ViewRunCommand
}

func (d *Daemon) openMarkdownTile(host, path string, callerSessionID protocol.SessionID, requestedMode string, focus bool, selectedProfile ...string) (desktopID, tileID string, found openedDocument, err error) {
	path = strings.TrimSpace(path)
	if path == "" {
		return "", "", found, fmt.Errorf("path is required")
	}
	if !filepath.IsAbs(path) {
		return "", "", found, fmt.Errorf("path must be absolute: %s", path)
	}
	explicitMode := strings.TrimSpace(requestedMode) != ""
	mode, err := normalizeMarkdownTileMode(requestedMode)
	if err != nil {
		return "", "", found, err
	}
	location, err := d.currentAgentInProfile(callerSessionID, firstProfile(selectedProfile))
	if err != nil {
		return "", "", found, err
	}
	host = d.machineFor(host).Outpost()
	document := tileDocument{host: host, path: filepath.Clean(path)}
	if host == "" && mode == "" {
		d.flushLiveDocForDocument(location.profileID, document)
	}
	read := protocol.TileDocumentReadMessage{Cmd: protocol.CmdTileDocumentRead, Path: document.path}
	if host != "" {
		read.Host = protocol.Ptr(host)
	}
	opened, err := Call[protocol.TileDocument](d.life.Context(), d.router(), read)
	if err != nil {
		return "", "", found, d.tileDocumentError(host, err)
	}
	switch {
	case opened.Review != nil:
		found.problems = opened.Review.Problems
	case opened.View != nil:
		found.problems = openProblems(d.withUnkeptStoreProblem(opened.View, document, location.profileID))
		found.commands = d.scopeViewCommands(opened.View, document, location.profileID).Commands
	}
	if opened.Review != nil || opened.View != nil {
		mode = ""
	}
	if host == "" && mode == "" {
		d.bumpLocalTileDocument(document)
	}
	tile := agentTile{
		tileID:     d.markdownTileID(document),
		tileKind:   string(layouttree.TileKindMarkdown),
		params:     d.storedTileParamsWithMode(document, mode),
		keepParams: !explicitMode && opened.Review == nil && opened.View == nil,
		sessionID:  location.sessionID,
	}
	d.openTileMu.Lock()
	defer d.openTileMu.Unlock()
	desktop, tileID, err := d.openAgentTile(location, tile, focus)
	if err != nil {
		return "", "", found, err
	}
	d.store.RecordFileActivity(store.FileActivity{ProfileID: location.profileID, Host: d.machineFor(host).ID(), Path: document.path, Source: store.FileActivitySourceOpened, SessionID: location.sessionID, At: time.Now()})
	return desktop.ID, tileID, found, nil
}

func (d *Daemon) openSeedTile(seedID string, callerSessionID protocol.SessionID, standalone, focus bool, selectedProfile ...string) (desktopID, tileID string, err error) {
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return "", "", err
	}
	selected := ""
	if len(selectedProfile) > 1 {
		selected = selectedProfile[1]
	}
	profile, err := d.resolveGardenProfile(callerSessionID, firstProfile(selectedProfile), selected)
	if err != nil {
		return "", "", err
	}
	if selected != "" && profile.ID != selected {
		owner, err := d.store.GetProfile(selected)
		if err != nil {
			return "", "", err
		}
		return "", "", fmt.Errorf("source session belongs to profile %q; app belongs to profile %q", profile.Name, owner.Name)
	}
	if err := d.requireSeedInProfile(seedID, profile.ID, false); err != nil {
		return "", "", err
	}
	location := agentLocation{profileID: profile.ID, desktopID: profile.CurrentDesktopID}
	if callerSessionID != "" && !standalone {
		location, err = d.agentLocation(callerSessionID)
		if err != nil {
			return "", "", err
		}
	}
	d.openTileMu.Lock()
	defer d.openTileMu.Unlock()
	desktop, tileID, err := d.openAgentTile(location, agentTile{
		tileID:    seedTileIDForID(seed.ID),
		tileKind:  string(layouttree.TileKindSeed),
		params:    seed.ID,
		sessionID: d.seedTileSession(seed.Tender, location),
	}, focus)
	if err != nil {
		return "", "", err
	}
	return desktop.ID, tileID, nil
}

func (d *Daemon) seedTileSession(tenderParty who.Party, location agentLocation) protocol.SessionID {
	tenderSessionID, ok := d.liveSessionOf(tenderParty)
	if !ok {
		return location.sessionID
	}
	if tender := d.store.Get(tenderSessionID); tender != nil && tender.ProfileID == location.profileID {
		return tenderSessionID
	}
	return location.sessionID
}

func markdownOpenHost(ctx context.Context, msg *protocol.OpenMarkdownMessage) string {
	if origin, remote := OriginOf(ctx); remote {
		return origin.Host
	}
	return protocol.Deref(msg.Host)
}

func (d *Daemon) openCommands() map[string]command.Handler {
	return map[string]command.Handler{"open": command.Typed(d.runOpen)}
}

func (d *Daemon) runOpen(ctx context.Context, c command.Caller, a command.OpenArgs) (any, error) {
	if seed := strings.TrimSpace(a.Seed); seed != "" {
		if _, _, err := d.openSeedTile(seed, c.Session, false, false, c.Profile); err != nil {
			return nil, fmt.Errorf("open_seed: %w", err)
		}
		return protocol.OpenResult{Opened: seed}, nil
	}
	if a.Path == "" {
		return nil, command.Refuse(command.CodeNoTarget, "missing <file.md|seed-id> argument")
	}
	path, found, err := d.callerPath(ctx, c, callerFile("path", a.Path))
	if err != nil {
		return nil, err
	}
	return found.explain(d.openMarkdownFor(ctx, c, path, a.Mode))
}

func (d *Daemon) openMarkdownFor(ctx context.Context, c command.Caller, path, mode string) (any, error) {
	host := ""
	if origin, remote := OriginOf(ctx); remote {
		host = origin.Host
	}
	_, _, found, err := d.openMarkdownTile(host, path, c.Session, mode, false)
	if err != nil {
		return nil, fmt.Errorf("open_markdown: %w", err)
	}
	return protocol.OpenResult{Opened: filepath.Clean(path), Problems: found.problems, Commands: found.commands}, nil
}

func (d *Daemon) handleOpenMarkdown(ctx context.Context, conn net.Conn, msg *protocol.OpenMarkdownMessage) {
	desktopID, tileID, found, err := d.openMarkdownTile(markdownOpenHost(ctx, msg), msg.Path, protocol.Deref(msg.SessionID), string(protocol.Deref(msg.Mode)), false)
	if err != nil {
		d.sendError(conn, fmt.Sprintf("open_markdown: %v", err))
		return
	}
	d.logf("open_markdown: %s as %s on desktop %s", strings.TrimSpace(msg.Path), tileID, desktopID)
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, ReviewProblems: found.problems})
}

func (d *Daemon) handleOpenSeed(conn net.Conn, msg *protocol.OpenSeedMessage) {
	desktopID, tileID, err := d.openSeedTile(msg.SeedID, protocol.Deref(msg.SessionID), protocol.Deref(msg.Standalone), false, protocol.Deref(msg.ProfileID))
	if err != nil {
		d.sendError(conn, fmt.Sprintf("open_seed: %v", err))
		return
	}
	d.logf("open_seed: %s as %s on desktop %s", strings.TrimSpace(msg.SeedID), tileID, desktopID)
	d.sendOK(conn)
}

func (d *Daemon) openSentFilesEnabled() bool {
	if d.store == nil {
		return true
	}
	return d.on(setting.OpenSentFilesEnabled)
}

func (d *Daemon) handleOpenSentFiles(conn net.Conn, msg *protocol.OpenSentFilesMessage) {
	sessionID := protocol.Deref(msg.SessionID)
	if msg.TerminalID != nil {
		sessionID = d.sessionInTerminal(*msg.TerminalID)
	}
	var paths []string
	for _, path := range msg.Paths {
		path = strings.TrimSpace(path)
		switch strings.ToLower(filepath.Ext(path)) {
		case ".md", ".markdown":
			if filepath.IsAbs(path) {
				paths = append(paths, filepath.Clean(path))
			} else {
				d.logf("open_sent_files: path must be absolute: %s", path)
			}
		default:
			d.logf("open_sent_files: dropped %s (no tile can show it)", path)
		}
	}
	if len(paths) > 0 {
		if monitor := d.sessionMonitor(sessionID); monitor != nil {
			if !monitor.ReportSentFiles(paths, time.Now(), d.awayFromHome(sessionID)) {
				d.sendError(conn, "sent file monitor view was not applied")
				return
			}
		} else {
			now := time.Now()
			for _, path := range paths {
				d.receiveSentFile(sessionID, path, now)
			}
		}
	}
	d.sendOK(conn)
}

func (d *Daemon) receiveSentFile(sessionID protocol.SessionID, path string, at time.Time) {
	host := d.sessionHost(sessionID)
	if d.openSentFilesEnabled() {
		desktopID, tileID, _, err := d.openMarkdownTile(host, path, sessionID, "", false)
		if err == nil {
			d.logf("open_sent_files: %s as %s on desktop %s", path, tileID, desktopID)
			return
		}
		d.logf("open_sent_files: %s: %v", path, err)
	}
	d.store.RecordFileActivity(d.sentFileActivity(sessionID, host, path, at))
}

func (d *Daemon) fileActivityProfileID(sessionID protocol.SessionID) string {
	if sessionID == "" {
		return ""
	}
	profileID, err := d.store.SessionProfileID(sessionID)
	if err != nil {
		return ""
	}
	return profileID
}

func (d *Daemon) sentFileActivity(sessionID protocol.SessionID, host, path string, at time.Time) store.FileActivity {
	profileID := ""
	if location, err := d.currentAgent(sessionID); err == nil {
		sessionID = location.sessionID
		profileID = location.profileID
	}
	if profileID == "" {
		profileID = d.fileActivityProfileID(sessionID)
	}
	return store.FileActivity{ProfileID: profileID, Host: d.machineFor(host).ID(), Path: path, Source: store.FileActivitySourceOpened, SessionID: sessionID, At: at}
}

func (d *Daemon) handleOpenMarkdownWS(client *wsClient, msg *protocol.OpenMarkdownMessage) {
	result := protocol.OpenMarkdownResultMessage{
		Event:   protocol.EventOpenMarkdownResult,
		Success: true,
		Path:    strings.TrimSpace(msg.Path),
	}
	if requestID := strings.TrimSpace(protocol.Deref(msg.RequestID)); requestID != "" {
		result.RequestID = protocol.Ptr(requestID)
	}
	client.holdArrangements()
	defer d.releaseArrangements(client)
	desktopID, tileID, _, err := d.openMarkdownTile(protocol.Deref(msg.Host), msg.Path, protocol.Deref(msg.SessionID), string(protocol.Deref(msg.Mode)), true, client.selectedProfile())
	if err != nil {
		result.Success = false
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
		return
	}
	result.DesktopID = protocol.Ptr(desktopID)
	result.TileID = protocol.Ptr(tileID)
	d.logf("open_markdown(ws): %s as %s on desktop %s", result.Path, tileID, desktopID)
	d.sendArrangement(client, protocol.Deref(result.RequestID), nil)
	d.sendToClient(client, result)
}

func (d *Daemon) handleOpenSeedWS(client *wsClient, msg *protocol.OpenSeedMessage) {
	result := protocol.OpenSeedResultMessage{
		Event:     protocol.EventOpenSeedResult,
		RequestID: msg.RequestID,
		SeedID:    strings.TrimSpace(msg.SeedID),
		Success:   true,
	}
	client.holdArrangements()
	defer d.releaseArrangements(client)
	desktopID, tileID, err := d.openSeedTile(msg.SeedID, protocol.Deref(msg.SessionID), protocol.Deref(msg.Standalone), true, protocol.Deref(msg.ProfileID), client.selectedProfile())
	if err != nil {
		result.Success = false
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
		return
	}
	result.DesktopID = protocol.Ptr(desktopID)
	result.TileID = protocol.Ptr(tileID)
	d.logf("open_seed(ws): %s as %s on desktop %s", result.SeedID, tileID, desktopID)
	d.sendArrangement(client, protocol.Deref(msg.RequestID), nil)
	d.sendToClient(client, result)
}

func (d *Daemon) runDesktopTileContent(done <-chan struct{}) {
	for {
		select {
		case <-done:
			return
		case <-d.desktopTiles.nudge:
			d.deliverDesktopTileContent()
		}
	}
}
