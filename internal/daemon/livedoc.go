package daemon

import (
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

// liveDocWriteOutDelay is the app's autosave delay (AUTOSAVE_S in notebook/mod.rs), so the file trails
// the last op as it trailed the last keystroke before live documents.
const LiveDocWriteOutDelay = 700 * time.Millisecond

const LiveDocWriteOutTimer stepclock.Name = "live-doc-write-out"

// liveDocDaemonClient is the client of the ops the daemon makes itself: outside writes and journal
// entries.
const liveDocDaemonClient = "attn"

type liveDocs struct {
	mu     sync.Mutex
	byPath map[string]*liveDoc
	byID   map[string]*liveDoc
	opened int
	gone   liveDocsGone
}

// liveDoc is one open Notebook document. Its owner goroutine (run) alone changes the document, its
// rev and its row; everything else reaches it through post.
type liveDoc struct {
	d     *Daemon
	id    string
	root  string
	inbox chan func()
	done  chan struct{}

	// Guarded by liveDocs.mu; changed only by the owner, so the owner reads them without the lock.
	rel  string
	path string

	// Guarded by liveDocs.mu: each open's client id and the connection it came on.
	members map[string]*wsClient
	holds   int
	clients int
	closing bool

	loadErr       error
	doc           *livedoc.Document
	rev           int
	writtenRev    int
	fileRev       int
	fileText      string
	history       []liveDocEntry
	floors        map[string]int
	reconciling   liveDocReconcile
	writeOutTimer stepclock.Timer
	refining      map[string]liveDocRefining
	refineRuns    int
	ended         bool
}

// liveDocEntry is one sequenced change, as the journal keeps it and live_doc_ops sends it.
type liveDocEntry struct {
	Rev          int                 `json:"rev"`
	Kind         string              `json:"kind"`
	Op           *livedoc.Op         `json:"op,omitempty"`
	Edit         *livedoc.Edit       `json:"edit,omitempty"`
	EditID       string              `json:"edit_id,omitempty"`
	Suggestion   *livedoc.Suggestion `json:"suggestion,omitempty"`
	SuggestionID string              `json:"suggestion_id,omitempty"`
}

const (
	liveDocSplices = string(protocol.LiveDocEntryKindSplices)
	liveDocRevert  = string(protocol.LiveDocEntryKindRevert)
	liveDocReview  = string(protocol.LiveDocEntryKindReview)
	liveDocAuthor  = string(protocol.LiveDocEntryKindAuthor)
	liveDocSuggest = string(protocol.LiveDocEntryKindSuggest)
	liveDocDismiss = string(protocol.LiveDocEntryKindDismiss)
)

// liveDocReconcile is what reconciling outside writes knows between write-outs (D19): a session's
// report waiting for the write it names, the edit of a write waiting for its author, and the hash of
// an outside write the document has taken in that the file still holds, so no write is taken in twice.
type liveDocReconcile struct {
	Report   *livedoc.Author `json:"report,omitempty"`
	Awaiting string          `json:"awaiting,omitempty"`
	Absorbed string          `json:"absorbed,omitempty"`
}

func (e liveDocEntry) applyTo(doc *livedoc.Document) ([]livedoc.Splice, error) {
	switch e.Kind {
	case liveDocSplices:
		by := livedoc.ByUser()
		if e.Edit != nil {
			by = *e.Edit
		}
		return e.Op.Splices, doc.Apply(*e.Op, by)
	case liveDocRevert:
		return doc.Revert(e.EditID)
	case liveDocReview:
		return nil, doc.Review(e.EditID)
	case liveDocAuthor:
		edit, ok := doc.Edits[e.Edit.ID]
		if !ok {
			return nil, fmt.Errorf("no edit %s", e.Edit.ID)
		}
		edit.Author = e.Edit.Author
		doc.Edits[edit.ID] = edit
		return nil, nil
	case liveDocSuggest:
		return nil, doc.Suggest(*e.Suggestion)
	case liveDocDismiss:
		doc.Dismiss(e.SuggestionID)
		return nil, nil
	}
	return nil, fmt.Errorf("unknown entry kind %q", e.Kind)
}

func (d *Daemon) liveDocCount() int {
	d.liveDocs.mu.Lock()
	defer d.liveDocs.mu.Unlock()
	return len(d.liveDocs.byID)
}

// acquire finds the live document at path, starting it when create allows, and joins client to it
// as a new member, under the client id it answers, or, without a client, holds it open until
// release. It answers nil when the document is not open and create is false, or when the daemon is
// stopping.
func (d *Daemon) acquireLiveDoc(root, rel string, client *wsClient, create bool) (*liveDoc, string) {
	path := filepath.Join(root, filepath.FromSlash(rel))
	r := &d.liveDocs
	for {
		r.mu.Lock()
		ld := r.byPath[path]
		if ld != nil && ld.closing {
			r.mu.Unlock()
			<-ld.done
			continue
		}
		start := false
		if ld == nil {
			if !create {
				r.mu.Unlock()
				return nil, ""
			}
			r.opened++
			ld = &liveDoc{d: d, id: "ld" + strconv.Itoa(r.opened), root: root, rel: rel, path: path,
				inbox: make(chan func(), 64), done: make(chan struct{}), members: map[string]*wsClient{}, floors: map[string]int{}}
			if r.byPath == nil {
				r.byPath, r.byID = map[string]*liveDoc{}, map[string]*liveDoc{}
			}
			r.byPath[path], r.byID[ld.id] = ld, ld
			start = true
		}
		clientID := ""
		if client == nil {
			ld.holds++
		} else {
			ld.clients++
			clientID = "c" + strconv.Itoa(ld.clients)
			ld.members[clientID] = client
		}
		r.mu.Unlock()
		if start && !d.life.Go("live document", ld.run) {
			r.mu.Lock()
			delete(r.byPath, path)
			delete(r.byID, ld.id)
			r.mu.Unlock()
			close(ld.done)
			return nil, ""
		}
		return ld, clientID
	}
}

// release lets go of a hold (no client id) or a member, and closes the document when nothing else
// holds it.
func (d *Daemon) releaseLiveDoc(ld *liveDoc, clientID string) {
	if last, ok := ld.forget(clientID); ok {
		ld.post(func() { ld.left(clientID, last) })
	}
}

// forget takes a member, or a hold, out of the document, and answers whether that was the last one:
// the document is closing from then on, so a new open waits for it and starts afresh.
func (ld *liveDoc) forget(clientID string) (last, ok bool) {
	r := &ld.d.liveDocs
	r.mu.Lock()
	defer r.mu.Unlock()
	if clientID == "" {
		ld.holds--
	} else if _, ok := ld.members[clientID]; ok {
		delete(ld.members, clientID)
	} else {
		return false, false
	}
	ld.closing = len(ld.members) == 0 && ld.holds == 0
	return ld.closing, true
}

func (ld *liveDoc) left(clientID string, last bool) {
	delete(ld.floors, clientID)
	if last {
		ld.close()
		return
	}
	ld.trimHistory()
}

// post runs fn on the owner; false when the document has already ended.
func (ld *liveDoc) post(fn func()) bool {
	select {
	case ld.inbox <- fn:
		return true
	case <-ld.done:
		return false
	}
}

// call runs fn on the owner and waits for it.
func (ld *liveDoc) call(fn func()) bool {
	ran := make(chan struct{})
	if !ld.post(func() { defer close(ran); fn() }) {
		return false
	}
	select {
	case <-ran:
		return true
	case <-ld.done:
		select {
		case <-ran:
			return true
		default:
			return false
		}
	}
}

func (ld *liveDoc) run() {
	defer close(ld.done)
	ld.loadErr = ld.load()
	if ld.loadErr != nil {
		ld.d.logf("live document %s: %v", ld.path, ld.loadErr)
	}
	for !ld.ended {
		select {
		case fn := <-ld.inbox:
			fn()
		case <-ld.d.life.Done():
			ld.stopWriteOut()
			return
		}
	}
}

func (ld *liveDoc) fs() *fsdoc.Store { return ld.d.fsStore(ld.root) }

func (ld *liveDoc) readFile() (string, bool, error) {
	exists, err := ld.fs().Exists(ld.rel)
	if err != nil || !exists {
		return "", false, err
	}
	content, _, err := ld.fs().Read(ld.rel)
	return string(content), true, err
}

func (ld *liveDoc) load() error {
	row, found, err := ld.d.store.LiveDoc(ld.path)
	if err != nil {
		return err
	}
	content, exists, err := ld.readFile()
	if err != nil {
		return err
	}
	if !found {
		if !exists {
			return fmt.Errorf("%s does not exist", ld.rel)
		}
		ld.doc, ld.fileText = livedoc.NewDocument(content), content
		return ld.storeWritten()
	}
	if !exists && len(row.Ops) == 0 {
		if err := ld.d.store.DeleteLiveDoc(ld.path); err != nil {
			return err
		}
		return fmt.Errorf("%s does not exist", ld.rel)
	}
	ld.doc = &livedoc.Document{}
	if err := json.Unmarshal(row.Written, ld.doc); err != nil {
		return fmt.Errorf("read its row: %w", err)
	}
	if err := json.Unmarshal(row.Reconcile, &ld.reconciling); err != nil {
		return fmt.Errorf("read its reconcile state: %w", err)
	}
	rowText := ld.doc.Text
	ld.rev, ld.writtenRev = row.WrittenRev, row.WrittenRev
	for _, op := range row.Ops {
		var e liveDocEntry
		if err := json.Unmarshal(op.Entry, &e); err != nil {
			return fmt.Errorf("read its journal at rev %d: %w", op.Rev, err)
		}
		if _, err := e.applyTo(ld.doc); err != nil {
			return fmt.Errorf("replay its journal at rev %d: %w", op.Rev, err)
		}
		ld.rev = op.Rev
		ld.history = append(ld.history, e)
	}
	ld.fileText, ld.fileRev = rowText, ld.writtenRev
	if exists && ld.rev > ld.writtenRev && changeSize(ld.doc.Text, content) < changeSize(rowText, content) {
		ld.fileText, ld.fileRev = ld.doc.Text, ld.rev
	}
	ld.failWaiting("attn restarted before the model answered")
	if ld.rev > ld.writtenRev || exists && content != ld.fileText {
		ld.writeOutNow()
	}
	return nil
}

func (ld *liveDoc) storeWritten() error {
	written, err := json.Marshal(ld.doc)
	if err != nil {
		return err
	}
	return ld.d.store.WriteLiveDoc(ld.path, ld.rev, written, ld.reconcileJSON())
}

func (ld *liveDoc) reconcileJSON() json.RawMessage {
	raw, _ := json.Marshal(ld.reconciling)
	return raw
}

// sequence applies e as the next rev, journals it, and sends it to the document's clients. A refused
// entry changes nothing.
func (ld *liveDoc) sequence(e liveDocEntry, client string) error {
	before := livedoc.Document{Fragment: ld.doc.Fragment, Edits: maps.Clone(ld.doc.Edits), Suggestions: ld.doc.Suggestions}
	splices, err := e.applyTo(ld.doc)
	if err != nil {
		return err
	}
	if e.Kind == liveDocRevert {
		e.Op = &livedoc.Op{Base: ld.rev, Client: client, Splices: splices}
	}
	e.Rev = ld.rev + 1
	entry, err := json.Marshal(e)
	if err == nil {
		err = ld.d.store.AppendLiveDocOp(ld.path, store.LiveDocOp{Rev: e.Rev, Entry: entry}, ld.reconcileJSON())
	}
	if err != nil {
		ld.doc.Fragment, ld.doc.Edits, ld.doc.Suggestions = before.Fragment, before.Edits, before.Suggestions
		ld.d.logf("live document %s: journal rev %d: %v", ld.path, e.Rev, err)
		return fmt.Errorf("the daemon could not keep it: %w", err)
	}
	ld.rev = e.Rev
	ld.history = append(ld.history, e)
	entries := []protocol.LiveDocEntry{recoded[protocol.LiveDocEntry](e)}
	for clientID, conn := range ld.memberConns() {
		ld.d.sendToClient(conn, protocol.LiveDocOpsMessage{Event: protocol.EventLiveDocOps, Doc: ld.id, Client: clientID, Entries: entries})
	}
	ld.armWriteOut()
	return nil
}

func (ld *liveDoc) memberConns() map[string]*wsClient {
	ld.d.liveDocs.mu.Lock()
	defer ld.d.liveDocs.mu.Unlock()
	return maps.Clone(ld.members)
}

func (ld *liveDoc) memberConn(clientID string) *wsClient {
	ld.d.liveDocs.mu.Lock()
	defer ld.d.liveDocs.mu.Unlock()
	return ld.members[clientID]
}

func (ld *liveDoc) sendSnapshot(clientID, requestID string) {
	conn := ld.memberConn(clientID)
	if conn == nil {
		return
	}
	msg := protocol.LiveDocSnapshotMessage{Event: protocol.EventLiveDocSnapshot, Success: ld.loadErr == nil}
	if requestID != "" {
		msg.RequestID = protocol.Ptr(requestID)
	}
	if ld.loadErr != nil {
		msg.Error = protocol.Ptr(ld.loadErr.Error())
	} else {
		document := recoded[protocol.LiveDocument](ld.doc.Fragment)
		document.Edits = recoded[protocol.RecordLiveDocEdit](ld.doc.Edits)
		document.Suggestions = recoded[[]protocol.LiveDocSuggestion](ld.doc.Suggestions)
		msg.Doc, msg.Path, msg.Client, msg.Rev, msg.Document = protocol.Ptr(ld.id), protocol.Ptr(ld.rel), protocol.Ptr(clientID), protocol.Ptr(ld.rev), &document
	}
	ld.d.sendToClient(conn, msg)
}

// recoded converts between a livedoc value and its wire shape, which share their JSON.
func recoded[T any](v any) T {
	var out T
	raw, err := json.Marshal(v)
	if err == nil {
		err = json.Unmarshal(raw, &out)
	}
	if err != nil {
		panic(fmt.Sprintf("live document wire shape: %v", err))
	}
	return out
}

func (ld *liveDoc) join(clientID, requestID string) {
	if ld.loadErr == nil {
		ld.floors[clientID] = ld.rev
	}
	ld.sendSnapshot(clientID, requestID)
	if ld.loadErr != nil {
		if last, ok := ld.forget(clientID); ok {
			ld.left(clientID, last)
		}
	}
}

func (ld *liveDoc) refuse(clientID, opID string, err error) {
	conn := ld.memberConn(clientID)
	if conn == nil {
		return
	}
	msg := protocol.LiveDocRefusedMessage{Event: protocol.EventLiveDocRefused, Doc: ld.id, Client: clientID, Error: err.Error()}
	if opID != "" {
		msg.OpID = protocol.Ptr(opID)
	}
	ld.d.sendToClient(conn, msg)
}

func (ld *liveDoc) receiveOp(clientID string, op livedoc.Op) {
	floor, joined := ld.floors[clientID]
	switch {
	case !joined:
		ld.refuse(clientID, op.ID, errors.New("this client has not opened the document"))
		return
	case op.ID == "":
		ld.refuse(clientID, op.ID, errors.New("an op needs an id"))
		return
	case op.Base > ld.rev:
		ld.refuse(clientID, op.ID, fmt.Errorf("base %d is past rev %d", op.Base, ld.rev))
		return
	case op.Base < floor:
		ld.refuse(clientID, op.ID, fmt.Errorf("base %d is before rev %d, which confirmed this client's last op; keep one op in flight", op.Base, floor))
		return
	}
	op.Client = clientID
	op = ld.transformed(op)
	if err := ld.sequence(liveDocEntry{Kind: liveDocSplices, Op: &op}, clientID); err != nil {
		ld.refuse(clientID, op.ID, err)
		return
	}
	ld.floors[clientID] = ld.rev
	ld.trimHistory()
}

// transformed rewrites op, made against op.Base, to apply at the current rev.
func (ld *liveDoc) transformed(op livedoc.Op) livedoc.Op {
	for _, e := range ld.history {
		if e.Rev > op.Base && e.Op != nil {
			op = livedoc.Transform(op, *e.Op)
		}
	}
	op.Base = ld.rev
	return op
}

// trimHistory forgets entries no client's next op and no reconcile needs to transform over.
func (ld *liveDoc) trimHistory() {
	floor := ld.fileRev
	for _, f := range ld.floors {
		floor = min(floor, f)
	}
	cut := 0
	for cut < len(ld.history) && ld.history[cut].Rev <= floor {
		cut++
	}
	if cut > 0 {
		ld.history = slices.Clone(ld.history[cut:])
	}
}

func (ld *liveDoc) receiveReview(clientID string, edits []string) {
	for _, id := range edits {
		if err := ld.sequence(liveDocEntry{Kind: liveDocReview, EditID: id}, clientID); err != nil {
			ld.refuse(clientID, "", fmt.Errorf("review %s: %w", id, err))
			return
		}
	}
}

func (ld *liveDoc) receiveRevert(clientID, edit string) {
	if err := ld.sequence(liveDocEntry{Kind: liveDocRevert, EditID: edit}, clientID); err != nil {
		ld.refuse(clientID, "", fmt.Errorf("revert %s: %w", edit, err))
	}
}

func (ld *liveDoc) armWriteOut() {
	if ld.writeOutTimer != nil {
		ld.writeOutTimer.Stop()
	}
	ld.writeOutTimer = ld.d.clock.AfterFunc(LiveDocWriteOutTimer, LiveDocWriteOutDelay, func() { ld.post(ld.writeOutNow) })
}

func (ld *liveDoc) stopWriteOut() {
	if ld.writeOutTimer != nil {
		ld.writeOutTimer.Stop()
		ld.writeOutTimer = nil
	}
}

func (ld *liveDoc) writeOutNow() {
	if ld.writeOut() {
		ld.d.broadcastFsChanged(ld.root, originUI, ld.rel)
	}
}

// writeOut writes the text to the file, after reconciling any outside write the file holds (D18),
// then stores the row and drops the journal (D17). It answers whether it wrote the file.
func (ld *liveDoc) writeOut() bool {
	ld.stopWriteOut()
	if ld.loadErr != nil {
		return false
	}
	var holds, wrote bool
	var wroteText, wroteHash string
	ld.d.mutateRoot(ld.root, func() []notebook.SelfWrite {
		content, exists, err := ld.readFile()
		if err != nil {
			ld.d.logf("live document %s: read for write-out: %v", ld.path, err)
			return nil
		}
		text := ld.doc.Text
		if exists && content != text && content != ld.fileText && notebook.Hash([]byte(content)) != ld.reconciling.Absorbed {
			if err := ld.reconcile(content); err != nil {
				ld.d.logf("live document %s: reconcile an outside write: %v", ld.path, err)
				return nil
			}
			text = ld.doc.Text
		} else {
			ld.reconciling.Report = nil
		}
		if exists && content == text || !exists && ld.rev == ld.fileRev {
			holds = exists
			return nil
		}
		base := ""
		if exists {
			base = notebook.Hash([]byte(content))
		}
		hash, conflict, err := ld.fs().Write(ld.rel, []byte(text), base)
		switch {
		case err != nil:
			ld.d.logf("live document %s: write-out: %v", ld.path, err)
			return nil
		case conflict != nil:
			ld.d.logf("live document %s: an outside write landed during write-out; the watcher reconciles it", ld.path)
			return nil
		}
		holds, wrote, wroteText, wroteHash = true, true, text, hash
		return []notebook.SelfWrite{{Rel: ld.rel, Hash: hash}}
	})
	if wrote {
		ld.d.syncLocalWrittenTileDocument(ld.path, wroteText, wroteHash)
		crashpoint.At(crashAfterLiveDocWritten)
	}
	if holds {
		ld.fileText, ld.fileRev, ld.reconciling.Absorbed = ld.doc.Text, ld.rev, ""
		ld.trimHistory()
		if err := ld.storeWritten(); err != nil {
			ld.d.logf("live document %s: store its row: %v", ld.path, err)
		} else {
			ld.writtenRev = ld.rev
			ld.stopWriteOut()
		}
	}
	return wrote
}

// reconcile applies what an outside write changed in the file as an unreviewed edit, word by word,
// authored by the session that reported writing it (D12, D19).
func (ld *liveDoc) reconcile(content string) error {
	op := livedoc.Op{ID: uuid.NewString(), Base: ld.fileRev, Client: liveDocDaemonClient, Splices: livedoc.Diff(ld.fileText, content)}
	op = ld.transformed(op)
	author := livedoc.Author{Kind: livedoc.AuthorUnknown}
	edit := livedoc.Edit{ID: uuid.NewString(), Activity: "File write", At: time.Now()}
	before := ld.reconciling
	if ld.reconciling.Report != nil {
		author, ld.reconciling.Report, ld.reconciling.Awaiting = *ld.reconciling.Report, nil, ""
	} else {
		ld.reconciling.Awaiting = edit.ID
	}
	ld.reconciling.Absorbed = notebook.Hash([]byte(content))
	edit.Author = author
	if err := ld.sequence(liveDocEntry{Kind: liveDocSplices, Op: &op, Edit: &edit}, liveDocDaemonClient); err != nil {
		ld.reconciling = before
		return err
	}
	return nil
}

// reported takes a session's report that it edited the file: it claims the outside write already
// reconciled without an author, or waits for the next one.
func (ld *liveDoc) reported(author livedoc.Author) {
	if edit, ok := ld.doc.Edits[ld.reconciling.Awaiting]; ok && edit.Author.Kind == livedoc.AuthorUnknown {
		ld.reconciling.Awaiting = ""
		edit.Author = author
		if err := ld.sequence(liveDocEntry{Kind: liveDocAuthor, Edit: &edit}, liveDocDaemonClient); err != nil {
			ld.d.logf("live document %s: claim an outside write: %v", ld.path, err)
		}
		return
	}
	ld.reconciling.Report, ld.reconciling.Awaiting = &author, ""
	if err := ld.d.store.SetLiveDocReconcile(ld.path, ld.reconcileJSON()); err != nil {
		ld.d.logf("live document %s: keep a report: %v", ld.path, err)
	}
}

// close writes the document out and evicts it, deleting its row when nothing is attributed or the
// file is gone (D20).
func (ld *liveDoc) close() {
	wrote := false
	if ld.loadErr == nil {
		ld.failWaiting("stopped when the note closed before the model answered")
		wrote = ld.writeOut()
		if exists, err := ld.fs().Exists(ld.rel); err == nil && ld.rev == ld.writtenRev && (!exists || len(ld.doc.Edits) == 0 && len(ld.doc.Suggestions) == 0) {
			if err := ld.d.store.DeleteLiveDoc(ld.path); err != nil {
				ld.d.logf("live document %s: delete its row: %v", ld.path, err)
			}
		}
	}
	r := &ld.d.liveDocs
	r.mu.Lock()
	if r.byPath[ld.path] == ld {
		delete(r.byPath, ld.path)
	}
	delete(r.byID, ld.id)
	r.mu.Unlock()
	ld.ended = true
	if wrote {
		ld.d.broadcastFsChanged(ld.root, originUI, ld.rel)
	}
}

// moveTo follows the file to rel after a rename, keeping the doc and its rev.
func (ld *liveDoc) moveTo(rel string) {
	path := filepath.Join(ld.root, filepath.FromSlash(rel))
	if err := ld.d.store.MoveLiveDoc(ld.path, path); err != nil {
		ld.d.logf("live document %s: follow it to %s: %v", ld.path, path, err)
		return
	}
	r := &ld.d.liveDocs
	r.mu.Lock()
	delete(r.byPath, ld.path)
	r.byPath[path] = ld
	ld.path, ld.rel = path, rel
	r.mu.Unlock()
	for clientID := range ld.floors {
		ld.sendSnapshot(clientID, "")
	}
}

// liveDocMember finds the document doc that the connection opened as client clientID.
func (d *Daemon) liveDocMember(conn *wsClient, doc, clientID string) *liveDoc {
	d.liveDocs.mu.Lock()
	defer d.liveDocs.mu.Unlock()
	ld := d.liveDocs.byID[doc]
	if ld == nil || clientID == "" || ld.members[clientID] != conn {
		return nil
	}
	return ld
}

func (d *Daemon) handleLiveDocOpen(client *wsClient, msg *protocol.LiveDocOpenMessage) {
	requestID := protocol.Deref(msg.RequestID)
	fail := func(err error) {
		d.sendToClient(client, protocol.LiveDocSnapshotMessage{Event: protocol.EventLiveDocSnapshot, RequestID: msg.RequestID, Error: protocol.Ptr(err.Error())})
	}
	_, root, err := d.fsStoreFor(client, "")
	if err != nil {
		fail(err)
		return
	}
	rel, err := fsdoc.CleanPath(msg.Path)
	if err != nil {
		fail(err)
		return
	}
	if !strings.EqualFold(filepath.Ext(rel), ".md") {
		fail(fmt.Errorf("%s is not a markdown file", rel))
		return
	}
	ld, clientID := d.acquireLiveDoc(root, rel, client, true)
	if ld == nil || !ld.post(func() { ld.join(clientID, requestID) }) {
		fail(errors.New("the daemon is stopping"))
	}
}

func (d *Daemon) handleLiveDocClose(client *wsClient, msg *protocol.LiveDocCloseMessage) {
	if ld := d.liveDocMember(client, msg.Doc, msg.Client); ld != nil {
		d.releaseLiveDoc(ld, msg.Client)
	}
}

func (d *Daemon) routeLiveDoc(conn *wsClient, doc, clientID, opID string, fn func(ld *liveDoc)) {
	ld := d.liveDocMember(conn, doc, clientID)
	if ld == nil || !ld.post(func() { fn(ld) }) {
		d.sendToClient(conn, protocol.LiveDocRefusedMessage{Event: protocol.EventLiveDocRefused, Doc: doc, Client: clientID, OpID: protocol.Ptr(opID), Error: "this client has not opened the document"})
	}
}

func (d *Daemon) handleLiveDocOp(client *wsClient, msg *protocol.LiveDocOpMessage) {
	op := recoded[livedoc.Op](msg.Op)
	d.routeLiveDoc(client, msg.Doc, msg.Client, op.ID, func(ld *liveDoc) { ld.receiveOp(msg.Client, op) })
}

func (d *Daemon) handleLiveDocReview(client *wsClient, msg *protocol.LiveDocReviewMessage) {
	d.routeLiveDoc(client, msg.Doc, msg.Client, "", func(ld *liveDoc) { ld.receiveReview(msg.Client, msg.Edits) })
}

func (d *Daemon) handleLiveDocRevert(client *wsClient, msg *protocol.LiveDocRevertMessage) {
	d.routeLiveDoc(client, msg.Doc, msg.Client, "", func(ld *liveDoc) { ld.receiveRevert(msg.Client, msg.Edit) })
}

// dropLiveDocClient takes a gone connection's members out of every document it held open.
func (d *Daemon) dropLiveDocClient(conn *wsClient) {
	type member struct {
		ld       *liveDoc
		clientID string
	}
	d.liveDocs.mu.Lock()
	var held []member
	for _, ld := range d.liveDocs.byID {
		for clientID, c := range ld.members {
			if c == conn {
				held = append(held, member{ld, clientID})
			}
		}
	}
	d.liveDocs.mu.Unlock()
	for _, m := range held {
		d.releaseLiveDoc(m.ld, m.clientID)
	}
}

// withOpenLiveDoc runs fn on the document at root/rel when an editor has it open, and answers false
// when none has.
func (d *Daemon) withOpenLiveDoc(root, rel string, fn func(ld *liveDoc)) bool {
	ld, _ := d.acquireLiveDoc(root, rel, nil, false)
	if ld == nil {
		return false
	}
	defer d.releaseLiveDoc(ld, "")
	loaded := false
	ld.call(func() {
		if loaded = ld.loadErr == nil; loaded {
			fn(ld)
		}
	})
	return loaded
}

// changeLiveDocForAgent runs change on the live document at root/rel for an agent's command and
// writes the document out before it answers, so the agent's next read of the file holds its change
// (D24). It answers the hash of the file it leaves. With open, a document no editor shows opens for
// the call and is evicted before it answers (D20); without, the call answers false for it.
func (d *Daemon) changeLiveDocForAgent(root, rel string, open bool, change func(ld *liveDoc) error) (string, bool, error) {
	ld, _ := d.acquireLiveDoc(root, rel, nil, open)
	if ld == nil {
		if open {
			return "", false, errors.New("the daemon is stopping")
		}
		return "", false, nil
	}
	var hash string
	var found bool
	var err error
	ran := ld.call(func() {
		if ld.loadErr != nil {
			if open {
				err = ld.loadErr
			}
			return
		}
		found = true
		if err = change(ld); err != nil {
			return
		}
		if ld.writeOut() {
			ld.d.broadcastFsChanged(ld.root, originUI, ld.rel)
		}
		if ld.fileRev != ld.rev {
			err = errors.New("the note holds the change, but attn could not write its file yet; the daemon log says why")
			return
		}
		hash = notebook.Hash([]byte(ld.fileText))
	})
	if !ran && err == nil {
		err = errors.New("the daemon is stopping")
	}
	if last, ok := ld.forget(""); ok && ld.post(func() { ld.left("", last) }) && last {
		<-ld.done
	}
	return hash, found, err
}

// appendLiveJournal adds a journal entry to the open journal document as an op by the session
// (D20). It answers false when the journal is not open, for a plain write instead.
func (d *Daemon) appendLiveJournal(root, rel, date, entry string, by livedoc.Author) (string, bool, error) {
	return d.changeLiveDocForAgent(root, rel, false, func(ld *liveDoc) error {
		next, err := notebook.AppendedJournal([]byte(ld.doc.Text), true, date, entry)
		if err != nil {
			return err
		}
		op := livedoc.Op{ID: uuid.NewString(), Base: ld.rev, Client: liveDocDaemonClient, Splices: livedoc.Diff(ld.doc.Text, string(next))}
		edit := livedoc.Edit{ID: uuid.NewString(), Author: by, Activity: "Journal entry", At: time.Now()}
		return ld.sequence(liveDocEntry{Kind: liveDocSplices, Op: &op, Edit: &edit}, liveDocDaemonClient)
	})
}

func (d *Daemon) sessionAuthor(id protocol.SessionID) livedoc.Author {
	author := livedoc.Author{Kind: livedoc.AuthorAgent, SessionID: string(id), Name: displayName(id, "", "")}
	if session := d.store.Get(id); session != nil {
		author.Harness, author.Name = session.Agent, sessionDisplayName(session)
	}
	return author
}

// liveDocEdited takes a session's report that it edited path: the document's next or last outside
// write is the session's. A document with a row but no editor opens for the claim and closes again.
func (d *Daemon) liveDocEdited(session protocol.SessionID, path string) {
	path = filepath.Clean(path)
	if !strings.EqualFold(filepath.Ext(path), ".md") {
		return
	}
	for root := range d.notebookRoots() {
		rel, err := filepath.Rel(root, path)
		if err != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
			continue
		}
		rel = filepath.ToSlash(rel)
		author := d.sessionAuthor(session)
		if d.withOpenLiveDoc(root, rel, func(ld *liveDoc) { ld.reported(author) }) {
			return
		}
		if rows, err := d.store.LiveDocPathsAt([]string{path}); err != nil || !slices.Contains(rows, path) {
			return
		}
		ld, _ := d.acquireLiveDoc(root, rel, nil, true)
		if ld == nil {
			return
		}
		ld.call(func() {
			if ld.loadErr == nil {
				ld.reported(author)
			}
		})
		d.releaseLiveDoc(ld, "")
		return
	}
}

// LiveDocForgetTimer forgets the rows of files that went away and came back nowhere.
const LiveDocForgetTimer stepclock.Name = "live-doc-forget"

// LiveDocForgetDelay is how long a gone file's row waits for the file to come back. A rename's two
// halves reach the watcher from one inotify read, at most one watch window (400 ms) apart, and a
// sync can apply them in separate passes; a minute is past both, so only a deletion meets it.
const LiveDocForgetDelay = time.Minute

// liveDocGone is a row whose file went away with the changed path under, waiting for the file to
// arrive elsewhere until due.
type liveDocGone struct {
	root, under string
	written     string
	due         time.Time
}

type liveDocsGone struct {
	mu     sync.Mutex
	byPath map[string]liveDocGone
	armed  bool
}

// liveDocFilesChanged lets rows and open documents follow the watcher's changed paths (D20): an
// open document reconciles an outside write at once, and a row whose file went away waits for the
// file to arrive elsewhere with the text it last wrote, in this batch or a later one, and is
// forgotten when it does not.
func (d *Daemon) liveDocFilesChanged(root string, rels []string) {
	abs := make([]string, len(rels))
	for i, rel := range rels {
		abs[i] = filepath.Join(root, filepath.FromSlash(rel))
	}
	d.liveDocsWent(root, abs)
	d.liveDocsArrived(root, abs)
}

func (d *Daemon) liveDocsWent(root string, abs []string) {
	rows, err := d.store.LiveDocPathsAt(abs)
	if err != nil {
		d.logf("live documents: rows at changed paths: %v", err)
		return
	}
	open := map[string]*liveDoc{}
	d.liveDocs.mu.Lock()
	for path, ld := range d.liveDocs.byPath {
		if ld.root == root && !ld.closing && underAny(path, abs) {
			open[path] = ld
		}
	}
	d.liveDocs.mu.Unlock()
	tracked := map[string]bool{}
	for _, path := range rows {
		tracked[path] = true
	}
	for path := range open {
		tracked[path] = true
	}
	for path := range tracked {
		if _, err := os.Stat(path); !errors.Is(err, os.ErrNotExist) {
			if ld := open[path]; ld != nil {
				ld.post(ld.writeOutNow)
			}
			continue
		}
		written, ok := d.liveDocWritten(path, open[path])
		if !ok {
			continue
		}
		d.liveDocWaitsForItsFile(path, liveDocGone{root: root, under: coveringPath(path, abs), written: written})
	}
}

func (d *Daemon) liveDocWritten(path string, ld *liveDoc) (string, bool) {
	if ld != nil {
		written := ""
		ld.call(func() { written = ld.fileText })
		return written, true
	}
	row, found, err := d.store.LiveDoc(path)
	if err != nil || !found {
		return "", false
	}
	var doc livedoc.Document
	if err := json.Unmarshal(row.Written, &doc); err != nil {
		d.logf("live documents: decode the written text of %s: %v", path, err)
		return "", false
	}
	return doc.Text, true
}

func (d *Daemon) liveDocWaitsForItsFile(path string, gone liveDocGone) {
	g := &d.liveDocs.gone
	g.mu.Lock()
	defer g.mu.Unlock()
	if g.byPath == nil {
		g.byPath = map[string]liveDocGone{}
	}
	gone.due = d.clock.Now().Add(LiveDocForgetDelay)
	g.byPath[path] = gone
	if !g.armed {
		g.armed = true
		d.clock.AfterFunc(LiveDocForgetTimer, LiveDocForgetDelay, d.forgetGoneLiveDocs)
	}
}

// liveDocsArrived moves each waiting row to the file that arrived with its text: the arrived path
// itself, or the same place under an arrived folder when the row's file went away with its folder.
func (d *Daemon) liveDocsArrived(root string, abs []string) {
	g := &d.liveDocs.gone
	g.mu.Lock()
	waiting := map[string]liveDocGone{}
	for path, gone := range g.byPath {
		if gone.root == root {
			waiting[path] = gone
		}
	}
	g.mu.Unlock()
	for path, gone := range waiting {
		for _, arrived := range abs {
			if _, isWaiting := waiting[arrived]; isWaiting {
				continue
			}
			to := filepath.Join(arrived, strings.TrimPrefix(path, gone.under))
			if content, err := os.ReadFile(to); err != nil || string(content) != gone.written || d.liveDocAt(to) {
				continue
			}
			d.followLiveDoc(root, path, to)
			break
		}
	}
}

func (d *Daemon) liveDocAt(path string) bool {
	d.liveDocs.mu.Lock()
	_, open := d.liveDocs.byPath[path]
	d.liveDocs.mu.Unlock()
	if open {
		return true
	}
	_, found, err := d.store.LiveDoc(path)
	return found || err != nil
}

func (d *Daemon) followLiveDoc(root, from, to string) {
	g := &d.liveDocs.gone
	g.mu.Lock()
	delete(g.byPath, from)
	g.mu.Unlock()
	d.liveDocs.mu.Lock()
	ld := d.liveDocs.byPath[from]
	d.liveDocs.mu.Unlock()
	if ld != nil {
		rel, err := filepath.Rel(root, to)
		if err != nil {
			d.logf("live documents: follow %s to %s: %v", from, to, err)
			return
		}
		ld.post(func() { ld.moveTo(filepath.ToSlash(rel)) })
		return
	}
	if err := d.store.MoveLiveDoc(from, to); err != nil {
		d.logf("live documents: follow %s to %s: %v", from, to, err)
	}
}

// forgetGoneLiveDocs deletes the rows whose files stayed away past their wait. An open document
// keeps its text, and its close deletes the row when the file is still gone.
func (d *Daemon) forgetGoneLiveDocs() {
	g := &d.liveDocs.gone
	g.mu.Lock()
	now := d.clock.Now()
	var forget []string
	next := time.Duration(0)
	for path, gone := range g.byPath {
		if wait := gone.due.Sub(now); wait > 0 {
			if next == 0 || wait < next {
				next = wait
			}
			continue
		}
		forget = append(forget, path)
		delete(g.byPath, path)
	}
	g.armed = next > 0
	if g.armed {
		d.clock.AfterFunc(LiveDocForgetTimer, next, d.forgetGoneLiveDocs)
	}
	g.mu.Unlock()
	for _, path := range forget {
		if _, err := os.Stat(path); !errors.Is(err, os.ErrNotExist) {
			continue
		}
		d.liveDocs.mu.Lock()
		_, open := d.liveDocs.byPath[path]
		d.liveDocs.mu.Unlock()
		if open {
			continue
		}
		if err := d.store.DeleteLiveDoc(path); err != nil {
			d.logf("live documents: delete the row of %s: %v", path, err)
		}
	}
}

// changeSize answers how many bytes turning a into b deletes and inserts.
func changeSize(a, b string) int {
	size := 0
	for _, s := range livedoc.Diff(a, b) {
		size += s.Del + len(s.Ins)
	}
	return size
}

func coveringPath(path string, changed []string) string {
	for _, c := range changed {
		if underAny(path, []string{c}) {
			return c
		}
	}
	return path
}

func underAny(path string, dirs []string) bool {
	for _, dir := range dirs {
		if path == dir || strings.HasPrefix(path, dir+string(filepath.Separator)) {
			return true
		}
	}
	return false
}
