package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/files"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/review"
	"github.com/victorarias/attn/internal/stepclock"
)

type watchedTileDocument struct {
	sig     tileContentSig
	shown   map[string]tileContentSig
	version int
}

func (doc *watchedTileDocument) watchShown(path string, now time.Time) {
	doc.shown = nil
	content, err := readMarkdownFile(path)
	if err != nil {
		return
	}
	var files []string
	if review.IsReview(content) {
		files = review.StopFiles(content)
	}
	doc.shown = map[string]tileContentSig{}
	for _, file := range files {
		doc.shown[file] = refreshTileContentHash(file, statSig(file), now)
	}
}

func (doc *watchedTileDocument) observe(path string, now time.Time) bool {
	next, differs := observeTileContent(path, doc.sig, now)
	doc.sig = next
	for file, sig := range doc.shown {
		next, shownDiffers := observeTileContent(file, sig, now)
		doc.shown[file] = next
		differs = differs || shownDiffers
	}
	if differs {
		doc.watchShown(path, now)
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
	}
}

func (d *Daemon) watchTileDocuments(_ context.Context, msg protocol.TileDocumentsWatchMessage) (protocol.TileDocumentVersions, error) {
	w := &d.tileDocuments
	now := d.clock.Now()
	w.mu.Lock()
	listed := make(map[string]*watchedTileDocument, len(msg.Documents))
	for _, path := range msg.Documents {
		doc := w.watched[path]
		if doc == nil {
			w.versions++
			doc = &watchedTileDocument{sig: refreshTileContentHash(path, statSig(path), now), version: w.versions}
			doc.watchShown(path, now)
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

func (w *tileDocumentWatch) observe(now time.Time) []protocol.TileDocumentVersion {
	w.mu.Lock()
	defer w.mu.Unlock()
	var changed []protocol.TileDocumentVersion
	for path, doc := range w.watched {
		if doc.observe(path, now) {
			w.versions++
			doc.version = w.versions
			changed = append(changed, protocol.TileDocumentVersion{Path: path, Version: doc.version})
		}
	}
	return changed
}

func (w *tileDocumentWatch) bumpWritten(filePath, text, hexHash string, now time.Time) (int, []protocol.TileDocumentVersion) {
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
	isReview := review.IsReview(text)

	w.mu.Lock()
	defer w.mu.Unlock()
	doc := w.watched[filePath]
	if doc == nil {
		return 0, nil
	}
	wasReview := len(doc.shown) > 0
	alreadyObserved := doc.sig.missing == sig.missing &&
		doc.sig.mod == sig.mod &&
		doc.sig.size == sig.size &&
		doc.sig.hasHash == sig.hasHash &&
		doc.sig.hash == sig.hash
	if alreadyObserved {
		if isReview || wasReview {
			return 0, nil
		}
		return doc.version, nil
	}
	doc.sig = sig
	w.versions++
	doc.version = w.versions
	if isReview || wasReview {
		doc.watchShown(filePath, now)
		return 0, []protocol.TileDocumentVersion{{Path: filePath, Version: doc.version}}
	}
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
	d.reportTileDocuments(d.tileDocuments.observe(d.clock.Now()))
}

func (d *Daemon) readTileDocument(ctx context.Context, msg protocol.TileDocumentReadMessage) (protocol.TileDocument, error) {
	if _, err := os.Stat(msg.Path); err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return protocol.TileDocument{}, fmt.Errorf("file not found: %s", msg.Path)
		}
		return protocol.TileDocument{}, err
	}
	if err := d.allowedDocumentRead(msg.ProfileID, msg.Path); err != nil {
		return protocol.TileDocument{}, err
	}
	if protocol.Deref(msg.Editor) {
		return d.readEditorDocument(msg.Path), nil
	}
	answer := protocol.TileDocument{Version: d.tileDocuments.version(msg.Path)}
	content, err := readMarkdownFile(msg.Path)
	answer.Content = content
	if err != nil {
		answer.Error = protocol.Ptr(err.Error())
		return answer, nil
	}
	answer.Hash = protocol.Ptr(notebook.Hash([]byte(content)))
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

func (d *Daemon) readEditorDocument(path string) protocol.TileDocument {
	answer := protocol.TileDocument{Version: d.tileDocuments.version(path)}
	content, err := readTextFile(path, fsdoc.MaxFileSize)
	if err == nil && !utf8.ValidString(content) {
		err = fmt.Errorf("%s is not UTF-8 text", path)
	}
	if err != nil {
		answer.Error = protocol.Ptr(err.Error())
		return answer
	}
	answer.Content, answer.Hash = content, protocol.Ptr(notebook.Hash([]byte(content)))
	return answer
}

var errDocumentOfNoProfile = errors.New("attn reads and saves a document only for a profile, and this request names none")

func (d *Daemon) allowedDocumentRead(profileID, path string) error {
	if profileID == "" {
		return errDocumentOfNoProfile
	}
	_, err := d.openDocumentHere(profileID, path)
	if none, missing := errors.AsType[*files.NoFile](err); missing {
		none.Machine = d.nameOfThisMachine()
	}
	return err
}

func (d *Daemon) openDocumentHere(profileID, path string) (files.File, error) {
	if source, inside := d.moduleSourceAt(profileID, path); inside {
		return files.OpenInside(d.home.modules.Folder(profileID, source.Module), source.Path)
	}
	if inHomes, inside := pathUnder(filepath.Join(d.dataRoot, crew.HomesDirName), path); inside {
		id, inHome, _ := strings.Cut(filepath.ToSlash(inHomes), "/")
		if member, _, err := d.crewMember(id); err == nil && member.ProfileID == profileID && member.InDataDir() {
			return files.OpenInside(member.HomeDir(d.dataRoot), inHome)
		}
	}
	if inCheckouts, inside := pathUnder(automationCheckouts(d.dataRoot), path); inside {
		session, inCheckout, _ := strings.Cut(filepath.ToSlash(inCheckouts), "/")
		if d.profileOfSession(protocol.SessionID(session)) == profileID {
			return files.OpenInside(filepath.Join(automationCheckouts(d.dataRoot), session), inCheckout)
		}
	}
	return d.openPathHere(profileID, path)
}

func (d *Daemon) readMarkdownFor(profileID, path string) (string, error) {
	if err := d.allowedDocumentRead(profileID, path); err != nil {
		return "", err
	}
	return readMarkdownFile(path)
}

func callForShownProfile[R any](d *Daemon, shown, asked string, msg protocol.Placed) (R, error) {
	if asked != "" && asked != shown {
		var none R
		return none, errors.New("the document was asked for in another profile than the app shows")
	}
	return Call[R](d.life.Context(), d.router(), msg)
}

func callForSave[R any](d *Daemon, call appCall, madeIn string, msg protocol.Placed) (R, error) {
	if call.trusted {
		return Call[R](d.life.Context(), d.router(), msg)
	}
	return callForShownProfile[R](d, call.profile, madeIn, msg)
}

func (d *Daemon) handleTileDocumentReadWS(call appCall, msg *protocol.TileDocumentReadMessage) {
	client := call.client
	result := protocol.TileDocumentReadResultMessage{Event: protocol.EventTileDocumentReadResult, RequestID: msg.RequestID}
	if !call.trusted {
		result.Error = protocol.Ptr("tile document read requires the authenticated attn app client")
		d.sendToClient(client, &result)
		return
	}
	document, err := callForShownProfile[protocol.TileDocument](d, call.profile, msg.ProfileID, *msg)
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
}

func (d *Daemon) allowedDocumentWrite(profileID, path string) error {
	if profileID == "" {
		return errDocumentOfNoProfile
	}
	if err := d.refuseOtherProfilesNotebook(profileID, path); err != nil {
		return err
	}
	_, outside := normalizeExternalRoot(filepath.Dir(path))
	if outside == nil {
		return nil
	}
	if root, err := d.notebookRoot(profileID); err == nil && resolvesUnder(root, path) {
		return nil
	}
	return fmt.Errorf("%s %w", path, outside)
}

func (d *Daemon) writeTileDocument(_ context.Context, msg protocol.TileDocumentWriteMessage) (protocol.TileDocumentWriteResultMessage, error) {
	if !filepath.IsAbs(msg.Path) {
		return protocol.TileDocumentWriteResultMessage{}, fmt.Errorf("the path must be absolute: %s", msg.Path)
	}
	clean := filepath.Clean(msg.Path)
	dir := filepath.Dir(clean)
	limit := maxMarkdownBytes
	if protocol.Deref(msg.Editor) {
		limit = fsdoc.MaxFileSize
	}
	raw := []byte(msg.Content)
	if len(raw) > limit {
		return protocol.TileDocumentWriteResultMessage{}, fmt.Errorf("file is too large to write (%d bytes, max %d)", len(raw), limit)
	}
	if err := d.allowedDocumentWrite(msg.ProfileID, clean); err != nil {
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
	version, changed := d.tileDocuments.bumpWritten(clean, msg.Content, hash, d.clock.Now())
	if version > 0 {
		result.Version = protocol.Ptr(version)
	}
	d.notifyWrittenTileDocument(changed)
	return result, nil
}

func (d *Daemon) syncLocalWrittenTileDocument(filePath, content, hash string) {
	clean := filepath.Clean(filePath)
	version, changed := d.tileDocuments.bumpWritten(clean, content, hash, d.clock.Now())
	if version > 0 {
		d.tileDocumentReported("", clean, version)
	}
	d.notifyWrittenTileDocument(changed)
}

func (d *Daemon) notifyWrittenTileDocument(changed []protocol.TileDocumentVersion) {
	if len(changed) > 0 {
		d.life.Go("reportTileDocuments", func() { d.reportTileDocuments(changed) })
	}
}

func (d *Daemon) handleTileDocumentWriteWS(call appCall, msg *protocol.TileDocumentWriteMessage) {
	client := call.client
	if !call.trusted {
		d.sendToClient(client, &protocol.TileDocumentWriteResultMessage{
			Event:     protocol.EventTileDocumentWriteResult,
			RequestID: msg.RequestID,
			Error:     protocol.Ptr("tile document write requires the authenticated attn app client"),
		})
		return
	}
	result, err := callForSave[protocol.TileDocumentWriteResultMessage](d, call, msg.ProfileID, *msg)
	if err != nil {
		result = protocol.TileDocumentWriteResultMessage{
			Event: protocol.EventTileDocumentWriteResult,
			Error: protocol.Ptr(d.tileDocumentError(protocol.Deref(msg.Host), err).Error()),
		}
	} else if result.Success && !protocol.Deref(result.Conflict) && result.Version != nil {
		written := tileDocument{host: protocol.Deref(msg.Host), path: path.Clean(msg.Path), profileID: msg.ProfileID}
		if written.host == "" {
			written.path = filepath.Clean(msg.Path)
		}
		d.recordWrittenTileDocument(written, msg.Content, protocol.Deref(result.Hash), *result.Version)
	}
	result.RequestID = msg.RequestID
	d.sendToClient(client, &result)
}
