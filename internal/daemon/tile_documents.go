package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/review"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/viewlang"
)

type documentKinds struct {
	view    bool
	scripts bool
}

func (d *Daemon) documentKinds() documentKinds {
	return documentKinds{view: d.on(setting.SurfacesEnabled), scripts: d.on(setting.ScriptedTilesEnabled)}
}

type watchedTileDocument struct {
	sig     tileContentSig
	kinds   documentKinds
	shown   map[string]tileContentSig
	version int
}

func (doc *watchedTileDocument) watchShown(path string, kinds documentKinds, now time.Time) {
	doc.kinds, doc.shown = kinds, nil
	content, err := readMarkdownFile(path)
	if err != nil {
		return
	}
	var files []string
	switch {
	case kinds.view && viewlang.IsView(content):
		files = viewFiles(path, content, kinds.scripts)
	case review.IsReview(content):
		files = review.StopFiles(content)
	}
	doc.shown = map[string]tileContentSig{}
	for _, file := range files {
		doc.shown[file] = refreshTileContentHash(file, statSig(file), now)
	}
}

func (doc *watchedTileDocument) observe(path string, kinds documentKinds, now time.Time) bool {
	next, differs := observeTileContent(path, doc.sig, now)
	doc.sig = next
	for file, sig := range doc.shown {
		next, shownDiffers := observeTileContent(file, sig, now)
		doc.shown[file] = next
		differs = differs || shownDiffers
	}
	if differs || kinds != doc.kinds {
		doc.watchShown(path, kinds, now)
		return true
	}
	return false
}

type tileDocumentWatch struct {
	mu       sync.Mutex
	versions int
	watched  map[string]*watchedTileDocument
	wake     chan struct{}
	poll     stepclock.Timer
}

func newTileDocumentWatch() tileDocumentWatch {
	return tileDocumentWatch{watched: map[string]*watchedTileDocument{}, wake: make(chan struct{}, 1)}
}

func (d *Daemon) unwatchTileDocuments(paths []string) {
	for _, path := range paths {
		d.releaseCodeNavigation(path)
		d.followViewRuns(path)
	}
}

func (d *Daemon) watchTileDocuments(_ context.Context, msg protocol.TileDocumentsWatchMessage) (protocol.TileDocumentVersions, error) {
	w := &d.tileDocuments
	now := d.clock.Now()
	kinds := d.documentKinds()
	pausepoint.At(pausepoint.ViewStartedTaking)
	restarted := d.viewRuns.setStarted(msg.Started)
	w.mu.Lock()
	listed := make(map[string]*watchedTileDocument, len(msg.Documents))
	for _, path := range msg.Documents {
		doc := w.watched[path]
		if doc == nil {
			w.versions++
			doc = &watchedTileDocument{sig: refreshTileContentHash(path, statSig(path), now), version: w.versions}
			doc.watchShown(path, kinds, now)
		}
		listed[path] = doc
	}
	var unlisted []string
	for path := range w.watched {
		if listed[path] == nil {
			unlisted = append(unlisted, path)
		}
	}
	w.watched = listed
	w.mu.Unlock()
	d.unwatchTileDocuments(unlisted)
	var changed []string
	for _, path := range msg.Documents {
		if d.followViewRuns(path) || slices.Contains(restarted, path) {
			changed = append(changed, path)
		}
	}
	w.bump(changed)
	answer := protocol.TileDocumentVersions{Documents: make([]protocol.TileDocumentVersion, 0, len(msg.Documents))}
	for _, path := range msg.Documents {
		answer.Documents = append(answer.Documents, protocol.TileDocumentVersion{Path: path, Version: w.version(path)})
	}
	select {
	case w.wake <- struct{}{}:
	default:
	}
	return answer, nil
}

func (w *tileDocumentWatch) observe(kinds documentKinds, now time.Time) []protocol.TileDocumentVersion {
	w.mu.Lock()
	defer w.mu.Unlock()
	var changed []protocol.TileDocumentVersion
	for path, doc := range w.watched {
		if doc.observe(path, kinds, now) {
			w.versions++
			doc.version = w.versions
			changed = append(changed, protocol.TileDocumentVersion{Path: path, Version: doc.version})
		}
	}
	return changed
}

func (w *tileDocumentWatch) bumpWritten(filePath, text, hexHash string, kinds documentKinds, now time.Time) (int, []protocol.TileDocumentVersion) {
	w.mu.Lock()
	_, watched := w.watched[filePath]
	w.mu.Unlock()
	if !watched {
		return 0, nil
	}
	sig := statSig(filePath)
	if !sig.missing {
		if decoded, err := hex.DecodeString(hexHash); err == nil && len(decoded) == sha256.Size {
			copy(sig.hash[:], decoded)
		} else {
			sig.hash = sha256.Sum256([]byte(text))
		}
		sig.hasHash = true
		sig.hashCheckedAt = now
	}
	isSpecial := (kinds.view && viewlang.IsView(text)) || review.IsReview(text)

	w.mu.Lock()
	defer w.mu.Unlock()
	doc := w.watched[filePath]
	if doc == nil {
		return 0, nil
	}
	wasSpecial := len(doc.shown) > 0
	alreadyObserved := doc.sig.missing == sig.missing &&
		doc.sig.mod == sig.mod &&
		doc.sig.size == sig.size &&
		doc.sig.hasHash == sig.hasHash &&
		doc.sig.hash == sig.hash &&
		doc.kinds == kinds
	if alreadyObserved {
		if isSpecial || wasSpecial {
			return 0, nil
		}
		return doc.version, nil
	}
	doc.sig = sig
	w.versions++
	doc.version = w.versions
	if isSpecial || wasSpecial {
		doc.watchShown(filePath, kinds, now)
		return 0, []protocol.TileDocumentVersion{{Path: filePath, Version: doc.version}}
	}
	doc.kinds = kinds
	return doc.version, nil
}

func (w *tileDocumentWatch) bump(paths []string) []protocol.TileDocumentVersion {
	w.mu.Lock()
	defer w.mu.Unlock()
	var changed []protocol.TileDocumentVersion
	for _, path := range paths {
		if doc := w.watched[path]; doc != nil {
			w.versions++
			doc.version = w.versions
			changed = append(changed, protocol.TileDocumentVersion{Path: path, Version: doc.version})
		}
	}
	return changed
}

func (w *tileDocumentWatch) bumpAll() []protocol.TileDocumentVersion {
	w.mu.Lock()
	paths := make([]string, 0, len(w.watched))
	for path := range w.watched {
		paths = append(paths, path)
	}
	w.mu.Unlock()
	return w.bump(paths)
}

func (d *Daemon) reportTileDocuments(changed []protocol.TileDocumentVersion) {
	for _, document := range changed {
		report := protocol.TileDocumentChangedMessage{Cmd: protocol.CmdTileDocumentChanged, Path: document.Path, Version: document.Version}
		if _, err := Call[struct{}](d.life.Context(), d.router(), report); err != nil {
			d.logf("tile document %s changed: %v", document.Path, err)
		}
	}
}

func (w *tileDocumentWatch) version(path string) int {
	w.mu.Lock()
	defer w.mu.Unlock()
	if doc := w.watched[path]; doc != nil {
		return doc.version
	}
	return 0
}

const TileDocumentPollTimer stepclock.Name = "tile-document-poll"

func (d *Daemon) runTileDocumentWatcher(done <-chan struct{}) {
	w := &d.tileDocuments
	idled := make(chan struct{}, 1)
	var armPoll func() bool
	armPoll = func() bool {
		return w.armPoll(func() stepclock.Timer {
			return d.life.AfterFunc(d.clock, string(TileDocumentPollTimer), markdownPollInterval, func() {
				d.pollTileDocuments()
				if !armPoll() {
					idled <- struct{}{}
				}
			})
		})
	}
	polling := false
	for {
		if !polling {
			polling = armPoll()
		}
		select {
		case <-done:
			w.stopPoll()
			return
		case <-w.wake:
		case <-idled:
			polling = false
		}
	}
}

func (w *tileDocumentWatch) armPoll(start func() stepclock.Timer) bool {
	w.mu.Lock()
	defer w.mu.Unlock()
	if len(w.watched) == 0 {
		return false
	}
	if w.poll == nil {
		w.poll = start()
	} else {
		w.poll.Reset(markdownPollInterval)
	}
	return true
}

func (w *tileDocumentWatch) stopPoll() {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.poll != nil {
		w.poll.Stop()
	}
}

func (d *Daemon) pollTileDocuments() {
	changed := d.tileDocuments.observe(d.documentKinds(), d.clock.Now())
	for _, document := range changed {
		d.followViewRuns(document.Path)
	}
	d.reportTileDocuments(changed)
}

func (d *Daemon) readTileDocument(ctx context.Context, msg protocol.TileDocumentReadMessage) (protocol.TileDocument, error) {
	if _, err := os.Stat(msg.Path); err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return protocol.TileDocument{}, fmt.Errorf("file not found: %s", msg.Path)
		}
		return protocol.TileDocument{}, err
	}
	answer := protocol.TileDocument{Version: d.tileDocuments.version(msg.Path)}
	content, err := readMarkdownFile(msg.Path)
	answer.Content = content
	if err != nil {
		answer.Error = protocol.Ptr(err.Error())
		return answer, nil
	}
	answer.Hash = protocol.Ptr(notebook.Hash([]byte(content)))
	kinds := d.documentKinds()
	if kinds.view && viewlang.IsView(content) {
		d.releaseCodeNavigation(msg.Path)
		answer.View = d.readView(msg.Path, content, kinds.scripts)
		return answer, nil
	}
	if !review.IsReview(content) {
		d.releaseCodeNavigation(msg.Path)
		return answer, nil
	}
	bundle, err := d.resolveReview(ctx, msg.Path, content)
	if err != nil {
		return answer, err
	}
	if answer.Version > 0 {
		d.needCodeNavigation(msg.Path, &bundle)
	}
	answer.Review = &bundle
	return answer, nil
}

func (d *Daemon) readTileAsset(_ context.Context, msg protocol.TileAssetReadMessage) (protocol.TileAssetReadResultMessage, error) {
	if !filepath.IsAbs(msg.Path) {
		return protocol.TileAssetReadResultMessage{}, fmt.Errorf("the path must be absolute: %s", msg.Path)
	}
	mimeType, err := assetMimeTypeFor(msg.Path)
	if err != nil {
		return protocol.TileAssetReadResultMessage{}, fmt.Errorf("%s: %w", msg.Path, err)
	}
	file, err := os.OpenFile(msg.Path, os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		return protocol.TileAssetReadResultMessage{}, err
	}
	defer file.Close()
	content, err := readAsset(file, msg.Path)
	if err != nil {
		return protocol.TileAssetReadResultMessage{}, err
	}
	return protocol.TileAssetReadResultMessage{
		Event:   protocol.EventTileAssetReadResult,
		Success: true,
		DataUri: protocol.Ptr("data:" + mimeType + ";base64," + base64.StdEncoding.EncodeToString(content)),
	}, nil
}

// readAsset reads a regular file that one message can carry, named name in what it refuses.
func readAsset(file *os.File, name string) ([]byte, error) {
	info, err := file.Stat()
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, fmt.Errorf("not a regular file: %s", name)
	}
	if info.Size() > maxAssetBytes {
		return nil, fmt.Errorf("%s is %d bytes; attn loads files up to %d bytes", name, info.Size(), maxAssetBytes)
	}
	content, err := io.ReadAll(io.LimitReader(file, maxAssetBytes+1))
	if err != nil {
		return nil, err
	}
	if len(content) > maxAssetBytes {
		return nil, fmt.Errorf("%s is over %d bytes; attn loads files up to %d bytes", name, maxAssetBytes, maxAssetBytes)
	}
	return content, nil
}

func (d *Daemon) handleTileDocumentReadWS(client *wsClient, msg *protocol.TileDocumentReadMessage) {
	d.life.Go("handleTileDocumentReadWS", func() {
		result := protocol.TileDocumentReadResultMessage{Event: protocol.EventTileDocumentReadResult, RequestID: msg.RequestID}
		document, err := Call[protocol.TileDocument](d.life.Context(), d.router(), *msg)
		switch {
		case err != nil:
			result.Error = protocol.Ptr(d.tileDocumentError(protocol.Deref(msg.Host), err).Error())
		case document.Error != nil:
			result.Error = document.Error
		default:
			result.Success = true
			result.Content = protocol.Ptr(document.Content)
			result.Hash = document.Hash
		}
		d.sendToClient(client, &result)
	})
}

func (d *Daemon) allowedTileWriteDir(dir string) error {
	_, err := normalizeExternalRoot(dir)
	if err == nil {
		return nil
	}
	canonDir := canonicalizeForComparison(dir)
	for root := range d.notebookRoots() {
		canonRoot := canonicalizeForComparison(root)
		if canonDir == canonRoot || strings.HasPrefix(canonDir, canonRoot+string(filepath.Separator)) {
			return nil
		}
	}
	return err
}

func (d *Daemon) writeTileDocument(_ context.Context, msg protocol.TileDocumentWriteMessage) (protocol.TileDocumentWriteResultMessage, error) {
	if !filepath.IsAbs(msg.Path) {
		return protocol.TileDocumentWriteResultMessage{}, fmt.Errorf("the path must be absolute: %s", msg.Path)
	}
	raw := []byte(msg.Content)
	if len(raw) > maxMarkdownBytes {
		return protocol.TileDocumentWriteResultMessage{}, fmt.Errorf("file is too large to write (%d bytes, max %d)", len(raw), maxMarkdownBytes)
	}
	clean := filepath.Clean(msg.Path)
	dir := filepath.Dir(clean)
	if err := d.allowedTileWriteDir(dir); err != nil {
		return protocol.TileDocumentWriteResultMessage{}, err
	}
	base := filepath.Base(clean)
	store := d.fsStore(dir).WithDotPaths()
	var (
		hash     string
		conflict *fsdoc.Conflict
		err      error
	)
	d.mutateRoot(dir, func() []notebook.SelfWrite {
		hash, conflict, err = store.Write(base, raw, protocol.Deref(msg.BaseHash))
		if err != nil || conflict != nil {
			return nil
		}
		return []notebook.SelfWrite{{Rel: base, Hash: hash}}
	})
	if err != nil {
		return protocol.TileDocumentWriteResultMessage{}, err
	}
	result := protocol.TileDocumentWriteResultMessage{
		Event:   protocol.EventTileDocumentWriteResult,
		Success: true,
	}
	if conflict != nil {
		result.Conflict = protocol.Ptr(true)
		if conflict.CurrentHash != "" {
			result.CurrentHash = protocol.Ptr(conflict.CurrentHash)
		}
		return result, nil
	}
	result.Hash = protocol.Ptr(hash)
	d.broadcastFsChanged(dir, originUI, base)
	version, changed := d.tileDocuments.bumpWritten(clean, msg.Content, hash, d.documentKinds(), d.clock.Now())
	if version > 0 {
		result.Version = protocol.Ptr(version)
	}
	d.notifyWrittenTileDocument(clean, version, changed)
	return result, nil
}

func (d *Daemon) syncLocalWrittenTileDocument(filePath, content, hash string) {
	clean := filepath.Clean(filePath)
	version, changed := d.tileDocuments.bumpWritten(clean, content, hash, d.documentKinds(), d.clock.Now())
	if version > 0 {
		d.recordWrittenTileDocument(tileDocument{path: clean}, content, hash, version)
	}
	d.notifyWrittenTileDocument(clean, version, changed)
}

func (d *Daemon) notifyWrittenTileDocument(clean string, version int, changed []protocol.TileDocumentVersion) {
	if len(changed) > 0 {
		d.life.Go("reportTileDocuments", func() {
			d.followViewRuns(clean)
			d.reportTileDocuments(changed)
		})
		return
	}
	if version > 0 && d.viewRuns.has(clean) {
		d.life.Go("followViewRuns", func() {
			d.followViewRuns(clean)
		})
	}
}

func (d *Daemon) handleTileDocumentWriteWS(client *wsClient, msg *protocol.TileDocumentWriteMessage) {
	if !client.isTrustedAppClient() {
		d.sendToClient(client, &protocol.TileDocumentWriteResultMessage{
			Event:     protocol.EventTileDocumentWriteResult,
			RequestID: msg.RequestID,
			Error:     protocol.Ptr("tile document write requires the authenticated attn app client"),
		})
		return
	}
	d.life.Go("handleTileDocumentWriteWS", func() {
		result, err := Call[protocol.TileDocumentWriteResultMessage](d.life.Context(), d.router(), *msg)
		if err != nil {
			result = protocol.TileDocumentWriteResultMessage{
				Event: protocol.EventTileDocumentWriteResult,
				Error: protocol.Ptr(d.tileDocumentError(protocol.Deref(msg.Host), err).Error()),
			}
		} else if result.Success && !protocol.Deref(result.Conflict) && result.Version != nil {
			host := protocol.Deref(msg.Host)
			docPath := msg.Path
			if host == "" {
				docPath = filepath.Clean(docPath)
			} else {
				docPath = path.Clean(docPath)
			}
			d.recordWrittenTileDocument(tileDocument{host: host, path: docPath}, msg.Content, protocol.Deref(result.Hash), *result.Version)
		}
		result.RequestID = msg.RequestID
		d.sendToClient(client, &result)
	})
}

func (d *Daemon) handleTileAssetReadWS(client *wsClient, msg *protocol.TileAssetReadMessage) {
	d.life.Go("handleTileAssetReadWS", func() {
		result, err := Call[protocol.TileAssetReadResultMessage](d.life.Context(), d.router(), *msg)
		if err != nil {
			result = protocol.TileAssetReadResultMessage{Event: protocol.EventTileAssetReadResult, Error: protocol.Ptr(d.tileDocumentError(protocol.Deref(msg.Host), err).Error())}
		}
		result.RequestID = msg.RequestID
		d.sendToClient(client, &result)
	})
}
