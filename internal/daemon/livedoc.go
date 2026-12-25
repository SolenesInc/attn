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
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

const LiveDocWriteOutDelay = livedoc.WriteOutDelay

const LiveDocWriteOutTimer stepclock.Name = "live-doc-write-out"

// liveDocDaemonClient is the client of the ops the daemon makes itself: outside writes and journal
// entries.
const liveDocDaemonClient = "attn"

type collabIndexEntry struct {
	backing docBacking
	collab  livedoc.Collab
}

type liveDocs struct {
	mu              sync.Mutex
	byPath          map[string]*liveDoc
	byID            map[string]*liveDoc
	collabs         map[string]collabIndexEntry
	collabGen       uint64
	collabsHydrated bool
	collabTouched   map[string]bool
	opened          int
	gone            liveDocsGone
}

type liveDoc struct {
	d     *Daemon
	id    string
	inbox chan func()
	done  chan struct{}

	backing docBacking

	members map[string]*wsClient
	holds   int
	clients int
	closing bool

	loadErr       error
	doc           *livedoc.Document
	rev           int
	writtenRev    int
	textRev       int
	fileRev       int
	fileText      string       // what the file held when attn last wrote it or took in an outside write
	unwritten     []livedoc.Op // turns fileText into doc.Text
	rowText       string       // the text that the stored row holds
	history       []liveDocEntry
	floors        map[string]int
	publishing    map[string]bool
	reconciling   liveDocReconcile
	writeOutTimer stepclock.Timer
	refining      map[string]liveDocRefining
	refineRuns    int
	ended         bool
}

type liveDocEntry struct {
	Rev          int                    `json:"rev"`
	Kind         string                 `json:"kind"`
	Op           *livedoc.Op            `json:"op,omitempty"`
	Edit         *livedoc.Edit          `json:"edit,omitempty"`
	EditID       string                 `json:"edit_id,omitempty"`
	Suggestion   *livedoc.Suggestion    `json:"suggestion,omitempty"`
	SuggestionID string                 `json:"suggestion_id,omitempty"`
	Thread       *livedoc.Thread        `json:"thread,omitempty"`
	ThreadID     string                 `json:"thread_id,omitempty"`
	ThreadIDs    []string               `json:"thread_ids,omitempty"`
	MessageIDs   []string               `json:"message_ids,omitempty"`
	Message      *livedoc.ThreadMessage `json:"message,omitempty"`
	Resolved     *bool                  `json:"resolved,omitempty"`
	Collab       *livedoc.Collab        `json:"collab,omitempty"`
}

const (
	liveDocSplices        = string(protocol.LiveDocEntryKindSplices)
	liveDocRevert         = string(protocol.LiveDocEntryKindRevert)
	liveDocReview         = string(protocol.LiveDocEntryKindReview)
	liveDocAuthor         = string(protocol.LiveDocEntryKindAuthor)
	liveDocSuggest        = string(protocol.LiveDocEntryKindSuggest)
	liveDocDismiss        = string(protocol.LiveDocEntryKindDismiss)
	liveDocThreadOpen     = string(protocol.LiveDocEntryKindThreadOpen)
	liveDocThreadReply    = string(protocol.LiveDocEntryKindThreadReply)
	liveDocThreadResolve  = string(protocol.LiveDocEntryKindThreadResolve)
	liveDocThreadsPublish = string(protocol.LiveDocEntryKindThreadsPublish)
	liveDocCollab         = string(protocol.LiveDocEntryKindCollab)
)

type liveDocReconcile struct {
	Report   *livedoc.Author `json:"report,omitempty"`
	Awaiting string          `json:"awaiting,omitempty"`
	Absorbed string          `json:"absorbed,omitempty"`
	// Outside turns the row's text into the text whose hash is Absorbed.
	Outside []livedoc.Splice `json:"outside,omitempty"`
}

func (r liveDocReconcile) absorbedText(rowText, content string) (string, bool) {
	if notebook.Hash([]byte(content)) == r.Absorbed {
		return content, true
	}
	doc := livedoc.NewDocument(rowText)
	if r.Absorbed == "" || doc.Apply(livedoc.Op{Splices: r.Outside}, livedoc.ByUser()) != nil {
		return "", false
	}
	return doc.Text, notebook.Hash([]byte(doc.Text)) == r.Absorbed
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
	case liveDocThreadOpen:
		return nil, doc.OpenThread(*e.Thread)
	case liveDocThreadReply:
		return nil, doc.ReplyThread(e.ThreadID, *e.Message, protocol.Deref(e.Resolved))
	case liveDocThreadResolve:
		return nil, doc.ResolveThread(e.ThreadID, protocol.Deref(e.Resolved))
	case liveDocThreadsPublish:
		doc.PublishThreadDrafts(e.ThreadIDs, e.MessageIDs)
		return nil, nil
	case liveDocCollab:
		doc.Collab = cloneCollab(e.Collab)
		return nil, nil
	}
	return nil, fmt.Errorf("unknown entry kind %q", e.Kind)
}

func (d *Daemon) liveDocCount() int {
	d.liveDocs.mu.Lock()
	defer d.liveDocs.mu.Unlock()
	return len(d.liveDocs.byID)
}

func (d *Daemon) acquireLiveDoc(backing docBacking, client *wsClient, create bool) (*liveDoc, string) {
	key := backing.Key()
	r := &d.liveDocs
	for {
		r.mu.Lock()
		ld := r.byPath[key]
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
			ld = &liveDoc{d: d, id: "ld" + strconv.Itoa(r.opened), backing: backing,
				inbox: make(chan func(), 64), done: make(chan struct{}), members: map[string]*wsClient{}, floors: map[string]int{}}
			if r.byPath == nil {
				r.byPath, r.byID = map[string]*liveDoc{}, map[string]*liveDoc{}
			}
			r.byPath[key], r.byID[ld.id] = ld, ld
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
			delete(r.byPath, key)
			delete(r.byID, ld.id)
			r.mu.Unlock()
			close(ld.done)
			return nil, ""
		}
		return ld, clientID
	}
}

func (d *Daemon) releaseLiveDoc(ld *liveDoc, clientID string) {
	if last, ok := ld.forget(clientID); ok {
		ld.post(func() { ld.left(clientID, last) })
	}
}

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

func (ld *liveDoc) post(fn func()) bool {
	select {
	case ld.inbox <- fn:
		return true
	case <-ld.done:
		return false
	}
}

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
		ld.d.logf("live document %s: %v", ld.backing.Key(), ld.loadErr)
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

func isTextMutatingKind(kind string) bool {
	return kind == liveDocSplices || kind == liveDocRevert
}

func isCollabMetadataKind(kind string) bool {
	switch kind {
	case liveDocThreadOpen, liveDocThreadReply, liveDocThreadResolve, liveDocThreadsPublish, liveDocCollab:
		return true
	}
	return false
}

func decodeLiveDocRow(row store.LiveDoc) (*livedoc.Document, string, liveDocReconcile, int, int, []liveDocEntry, error) {
	doc := &livedoc.Document{}
	if err := json.Unmarshal(row.Written, doc); err != nil {
		return nil, "", liveDocReconcile{}, 0, 0, nil, fmt.Errorf("read its row: %w", err)
	}
	rowText := doc.Text
	var reconciling liveDocReconcile
	if err := json.Unmarshal(row.Reconcile, &reconciling); err != nil {
		return nil, "", liveDocReconcile{}, 0, 0, nil, fmt.Errorf("read its reconcile state: %w", err)
	}
	rev := row.WrittenRev
	lastTextRev := row.WrittenRev
	history := make([]liveDocEntry, 0, len(row.Ops))
	for _, op := range row.Ops {
		var e liveDocEntry
		if err := json.Unmarshal(op.Entry, &e); err != nil {
			return nil, "", liveDocReconcile{}, 0, 0, nil, fmt.Errorf("read its journal at rev %d: %w", op.Rev, err)
		}
		if _, err := e.applyTo(doc); err != nil {
			return nil, "", liveDocReconcile{}, 0, 0, nil, fmt.Errorf("replay its journal at rev %d: %w", op.Rev, err)
		}
		rev = op.Rev
		if isTextMutatingKind(e.Kind) {
			lastTextRev = op.Rev
		}
		history = append(history, e)
	}
	return doc, rowText, reconciling, rev, lastTextRev, history, nil
}

func (ld *liveDoc) load() error {
	key := ld.backing.Key()
	row, found, err := ld.d.store.LiveDoc(key)
	if err != nil {
		return err
	}
	content, exists, err := ld.backing.Read(ld.d.life.Context())
	if err != nil {
		return err
	}
	if !found {
		if !exists {
			return fmt.Errorf("%s does not exist", ld.backing.Display())
		}
		maxRev, err := ld.d.store.MaxLiveDocOpRev(key)
		if err != nil {
			return err
		}
		ld.doc, ld.fileText = livedoc.NewDocument(content), content
		if maxRev > 0 {
			ld.rev = maxRev + 1
			ld.writtenRev = ld.rev
			ld.fileRev = ld.rev
			ld.textRev = ld.rev
		}
		return ld.storeWritten()
	}
	if !exists && len(row.Ops) == 0 {
		if err := ld.d.store.DeleteLiveDoc(key); err != nil {
			return err
		}
		ld.d.liveDocs.setCollab(ld.backing, nil)
		return fmt.Errorf("%s does not exist", ld.backing.Display())
	}
	doc, rowText, reconciling, rev, lastTextRev, history, err := decodeLiveDocRow(row)
	if err != nil {
		return err
	}
	if !exists && lastTextRev <= row.WrittenRev {
		if err := ld.d.store.DeleteLiveDoc(key); err != nil {
			return err
		}
		ld.d.liveDocs.setCollab(ld.backing, nil)
		return fmt.Errorf("%s does not exist", ld.backing.Display())
	}
	ld.doc, ld.reconciling, ld.rev, ld.writtenRev, ld.textRev, ld.history = doc, reconciling, rev, row.WrittenRev, lastTextRev, history
	ld.d.liveDocs.setCollab(ld.backing, ld.doc.Collab)
	ld.rowText, ld.fileText, ld.fileRev = rowText, rowText, ld.writtenRev
	for _, e := range history {
		if e.Op != nil {
			ld.unwritten = append(ld.unwritten, *e.Op)
		}
	}
	if absorbed, ok := ld.reconciling.absorbedText(rowText, content); ok {
		ld.fileText, ld.unwritten = absorbed, []livedoc.Op{{Client: liveDocDaemonClient, Splices: livedoc.Diff(absorbed, ld.doc.Text)}}
	}
	if exists && ld.rev > ld.writtenRev && changeSize(ld.doc.Text, content) < changeSize(ld.fileText, content) {
		ld.fileText, ld.fileRev, ld.unwritten = ld.doc.Text, ld.rev, nil
	}
	ld.failWaiting("attn restarted before the model answered")
	if ld.textRev > ld.fileRev || exists && content != ld.fileText {
		ld.writeOutNow()
	}
	return nil
}

func (ld *liveDoc) storeWritten() error {
	written, err := json.Marshal(ld.doc)
	if err != nil {
		return err
	}
	if err := ld.d.store.WriteLiveDoc(ld.backing.Key(), ld.rev, written, ld.reconcileJSON()); err != nil {
		return err
	}
	ld.rowText = ld.doc.Text
	return nil
}

func (ld *liveDoc) reconcileJSON() json.RawMessage {
	raw, _ := json.Marshal(ld.reconciling)
	return raw
}

func (ld *liveDoc) sequence(e liveDocEntry, client string) error {
	before := livedoc.Document{
		Fragment:    ld.doc.Fragment,
		Edits:       maps.Clone(ld.doc.Edits),
		Suggestions: ld.doc.Suggestions,
		Threads:     ld.doc.Threads,
		Collab:      cloneCollab(ld.doc.Collab),
	}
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
		err = ld.d.store.AppendLiveDocOp(ld.backing.Key(), store.LiveDocOp{Rev: e.Rev, Entry: entry}, ld.reconcileJSON())
	}
	if err != nil {
		ld.doc.Fragment, ld.doc.Edits, ld.doc.Suggestions, ld.doc.Threads, ld.doc.Collab =
			before.Fragment, before.Edits, before.Suggestions, before.Threads, before.Collab
		ld.d.logf("live document %s: journal rev %d: %v", ld.backing.Key(), e.Rev, err)
		return fmt.Errorf("the daemon could not keep it: %w", err)
	}
	if e.Kind == liveDocCollab {
		ld.d.liveDocs.setCollab(ld.backing, ld.doc.Collab)
	}
	ld.rev = e.Rev
	if isTextMutatingKind(e.Kind) {
		ld.textRev = e.Rev
	}
	ld.history = append(ld.history, e)
	if e.Op != nil {
		ld.unwritten = append(ld.unwritten, *e.Op)
	}
	entries := []protocol.LiveDocEntry{recoded[protocol.LiveDocEntry](e)}
	for clientID, conn := range ld.memberConns() {
		ld.d.sendToClient(conn, protocol.LiveDocOpsMessage{Event: protocol.EventLiveDocOps, Doc: ld.id, Client: clientID, Entries: entries})
	}
	if !isCollabMetadataKind(e.Kind) {
		ld.armWriteOut()
	}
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

func (ld *liveDoc) findCommittedOp(opID string) (liveDocEntry, bool) {
	if opID == "" {
		return liveDocEntry{}, false
	}
	for i := len(ld.history) - 1; i >= 0; i-- {
		if e := ld.history[i]; e.Op != nil && e.Op.ID == opID {
			return e, true
		}
	}
	if row, found, err := ld.d.store.FindLiveDocOpByID(ld.backing.Key(), opID); err == nil && found {
		var e liveDocEntry
		if json.Unmarshal(row.Entry, &e) == nil {
			return e, true
		}
	}
	return liveDocEntry{}, false
}

func (ld *liveDoc) entriesSince(sinceRev int) ([]liveDocEntry, bool) {
	if sinceRev < 0 || sinceRev >= ld.rev {
		return nil, false
	}
	wantCount := ld.rev - sinceRev
	if len(ld.history) > 0 && ld.history[0].Rev <= sinceRev+1 {
		out := make([]liveDocEntry, 0, wantCount)
		for _, e := range ld.history {
			if e.Rev > sinceRev {
				out = append(out, e)
			}
		}
		if len(out) == wantCount && out[0].Rev == sinceRev+1 && out[len(out)-1].Rev == ld.rev {
			return out, true
		}
	}
	rows, err := ld.d.store.LiveDocOpsSince(ld.backing.Key(), sinceRev)
	if err != nil || len(rows) != wantCount {
		return nil, false
	}
	out := make([]liveDocEntry, 0, len(rows))
	for i, row := range rows {
		if row.Rev != sinceRev+1+i {
			return nil, false
		}
		var e liveDocEntry
		if err := json.Unmarshal(row.Entry, &e); err != nil {
			return nil, false
		}
		out = append(out, e)
	}
	return out, true
}

func (ld *liveDoc) sendSnapshot(clientID, requestID string, sinceRev *int, pendingOpID string) {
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
		document.Threads = recoded[[]protocol.LiveDocThread](ld.doc.Threads)
		if ld.doc.Collab != nil {
			collab := recoded[protocol.LiveDocCollab](ld.doc.Collab)
			document.Collab = &collab
		}
		msg.Doc, msg.Path, msg.Client, msg.Rev, msg.Document = protocol.Ptr(ld.id), protocol.Ptr(ld.backing.Display()), protocol.Ptr(clientID), protocol.Ptr(ld.rev), &document
		if pendingOpID != "" {
			_, applied := ld.findCommittedOp(pendingOpID)
			msg.PendingOpApplied = protocol.Ptr(applied)
		}
		if sinceRev != nil && *sinceRev >= 0 && *sinceRev < ld.rev {
			if entries, ok := ld.entriesSince(*sinceRev); ok {
				wireEntries := make([]protocol.LiveDocEntry, len(entries))
				for i, e := range entries {
					wireEntries[i] = recoded[protocol.LiveDocEntry](e)
				}
				msg.SinceEntries = wireEntries
			}
		}
	}
	ld.d.sendToClient(conn, msg)
}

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

func (ld *liveDoc) join(clientID, requestID, profileID string, sinceRev *int, pendingOpID string) {
	if ld.loadErr == nil && ld.doc.Collab != nil && ld.doc.Collab.Active && ld.doc.Collab.ProfileID != profileID {
		if conn := ld.memberConn(clientID); conn != nil {
			msg := protocol.LiveDocSnapshotMessage{
				Event: protocol.EventLiveDocSnapshot,
				Error: protocol.Ptr("another profile is already collaborating on this document"),
			}
			if requestID != "" {
				msg.RequestID = protocol.Ptr(requestID)
			}
			ld.d.sendToClient(conn, msg)
		}
		if last, ok := ld.forget(clientID); ok {
			ld.left(clientID, last)
		}
		return
	}
	if ld.loadErr == nil {
		ld.floors[clientID] = ld.rev
	}
	ld.sendSnapshot(clientID, requestID, sinceRev, pendingOpID)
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
	}
	if existing, found := ld.findCommittedOp(op.ID); found {
		if existing.Rev > ld.rev {
			existing.Rev = ld.rev
		}
		if conn := ld.memberConn(clientID); conn != nil {
			ld.d.sendToClient(conn, protocol.LiveDocOpsMessage{
				Event:   protocol.EventLiveDocOps,
				Doc:     ld.id,
				Client:  clientID,
				Entries: []protocol.LiveDocEntry{recoded[protocol.LiveDocEntry](existing)},
			})
		}
		ld.floors[clientID] = max(floor, existing.Rev)
		return
	}
	switch {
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

func (ld *liveDoc) transformed(op livedoc.Op) livedoc.Op {
	for _, e := range ld.history {
		if e.Rev > op.Base && e.Op != nil {
			op = livedoc.Transform(op, *e.Op)
		}
	}
	op.Base = ld.rev
	return op
}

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
	if wrote, _, _ := ld.writeOut(); wrote {
		ld.backing.NotifyChanged()
	}
}

func (ld *liveDoc) syncFile() error {
	if ld.textRev > ld.fileRev {
		ld.writeOutNow()
	}
	if ld.textRev > ld.fileRev {
		return errors.New("the document holds the change, but attn could not write its file yet; the daemon log says why")
	}
	return nil
}

func (ld *liveDoc) writeOut() (wrote, knownExists, exists bool) {
	ld.stopWriteOut()
	if ld.loadErr != nil {
		return false, false, false
	}
	var holds bool
	var wroteText string
	var writeRes docWriteResult
	key := ld.backing.Key()
	ctx := ld.d.life.Context()
	ld.backing.WithWriteLock(func() (string, bool) {
		content, present, err := ld.backing.Read(ctx)
		if err != nil {
			ld.d.logf("live document %s: read for write-out: %v", key, err)
			return "", false
		}
		knownExists, exists = true, present
		text := ld.doc.Text
		if present && content != text && content != ld.fileText {
			if err := ld.reconcile(content); err != nil {
				ld.d.logf("live document %s: reconcile an outside write: %v", key, err)
				return "", false
			}
			text = ld.doc.Text
		} else {
			ld.reconciling.Report = nil
		}
		if present && content == text || !present && ld.textRev <= ld.fileRev {
			holds = present
			return "", false
		}
		base := ""
		if present {
			base = notebook.Hash([]byte(content))
		}
		res, err := ld.backing.Write(ctx, text, base)
		switch {
		case err != nil:
			ld.d.logf("live document %s: write-out: %v", key, err)
			return "", false
		case res.conflict:
			ld.d.logf("live document %s: an outside write landed during write-out; the watcher reconciles it", key)
			return "", false
		}
		holds, wrote, exists, wroteText, writeRes = true, true, true, text, res
		return res.hash, true
	})
	if wrote {
		ld.backing.AfterWrite(wroteText, writeRes)
		crashpoint.At(crashAfterLiveDocWritten)
	}
	if holds {
		ld.fileText, ld.fileRev, ld.unwritten = ld.doc.Text, ld.rev, nil
		ld.reconciling.Absorbed, ld.reconciling.Outside = "", nil
		ld.trimHistory()
		if err := ld.storeWritten(); err != nil {
			ld.d.logf("live document %s: store its row: %v", key, err)
		} else {
			ld.writtenRev = ld.rev
			ld.stopWriteOut()
		}
	}
	return wrote, knownExists, exists
}

func (ld *liveDoc) reconcile(content string) error {
	op := livedoc.Op{ID: uuid.NewString(), Base: ld.rev, Client: liveDocDaemonClient, Splices: livedoc.Diff(ld.fileText, content)}
	unwritten := make([]livedoc.Op, len(ld.unwritten))
	for i, ours := range ld.unwritten {
		op, unwritten[i] = livedoc.TransformBoth(op, ours)
	}
	author := livedoc.Author{Kind: livedoc.AuthorUnknown}
	edit := livedoc.Edit{ID: uuid.NewString(), Activity: "File write", At: stepclock.Process().Wall()}
	before := ld.reconciling
	if ld.reconciling.Report != nil {
		author, ld.reconciling.Report, ld.reconciling.Awaiting = *ld.reconciling.Report, nil, ""
	} else {
		ld.reconciling.Awaiting = edit.ID
	}
	ld.reconciling.Absorbed = notebook.Hash([]byte(content))
	ld.reconciling.Outside = livedoc.Diff(ld.rowText, content)
	edit.Author = author
	if err := ld.sequence(liveDocEntry{Kind: liveDocSplices, Op: &op, Edit: &edit}, liveDocDaemonClient); err != nil {
		ld.reconciling = before
		return err
	}
	ld.fileText, ld.unwritten = content, unwritten
	return nil
}

func (ld *liveDoc) reported(author livedoc.Author) {
	if edit, ok := ld.doc.Edits[ld.reconciling.Awaiting]; ok && edit.Author.Kind == livedoc.AuthorUnknown {
		ld.reconciling.Awaiting = ""
		edit.Author = author
		if err := ld.sequence(liveDocEntry{Kind: liveDocAuthor, Edit: &edit}, liveDocDaemonClient); err != nil {
			ld.d.logf("live document %s: claim an outside write: %v", ld.backing.Key(), err)
		}
		return
	}
	ld.reconciling.Report, ld.reconciling.Awaiting = &author, ""
	if err := ld.d.store.SetLiveDocReconcile(ld.backing.Key(), ld.reconcileJSON()); err != nil {
		ld.d.logf("live document %s: keep a report: %v", ld.backing.Key(), err)
	}
}

func (ld *liveDoc) hasRetainedState() bool {
	return len(ld.doc.Edits) > 0 ||
		len(ld.doc.Suggestions) > 0 ||
		len(ld.doc.Threads) > 0 ||
		(ld.doc.Collab != nil && ld.doc.Collab.Active)
}

func (ld *liveDoc) close() {
	wrote := false
	key := ld.backing.Key()
	if ld.loadErr == nil {
		ld.failWaiting("stopped when the note closed before the model answered")
		if ld.textRev > ld.fileRev {
			var knownExists, exists bool
			wrote, knownExists, exists = ld.writeOut()
			if knownExists && ld.rev == ld.writtenRev && (!exists || !ld.hasRetainedState()) {
				var err error
				if exists {
					err = ld.d.store.CloseLiveDocKeepOps(key)
				} else {
					err = ld.d.store.DeleteLiveDoc(key)
				}
				if err != nil {
					ld.d.logf("live document %s: close its row: %v", key, err)
				}
				ld.d.liveDocs.setCollab(ld.backing, nil)
			}
		} else if !ld.hasRetainedState() {
			if err := ld.d.store.CloseLiveDocKeepOps(key); err != nil {
				ld.d.logf("live document %s: close its row: %v", key, err)
			}
			ld.d.liveDocs.setCollab(ld.backing, nil)
		}
	}
	r := &ld.d.liveDocs
	r.mu.Lock()
	if r.byPath[key] == ld {
		delete(r.byPath, key)
	}
	delete(r.byID, ld.id)
	r.mu.Unlock()
	ld.ended = true
	if wrote {
		ld.backing.NotifyChanged()
	}
}

func (ld *liveDoc) moveTo(rel string) {
	oldKey := ld.backing.Key()
	next := ld.backing.Move(rel)
	newKey := next.Key()
	if newKey == oldKey {
		return
	}
	if err := ld.d.store.MoveLiveDoc(oldKey, newKey); err != nil {
		ld.d.logf("live document %s: follow it to %s: %v", oldKey, newKey, err)
		return
	}
	r := &ld.d.liveDocs
	r.mu.Lock()
	delete(r.byPath, oldKey)
	r.byPath[newKey] = ld
	ld.backing = next
	r.mu.Unlock()
	r.moveCollab(oldKey, next)
	for clientID := range ld.floors {
		ld.sendSnapshot(clientID, "", nil, "")
	}
}

func (d *Daemon) liveDocMember(conn *wsClient, doc, clientID string) *liveDoc {
	d.liveDocs.mu.Lock()
	defer d.liveDocs.mu.Unlock()
	ld := d.liveDocs.byID[doc]
	if ld == nil || clientID == "" || ld.members[clientID] != conn {
		return nil
	}
	return ld
}

func (d *Daemon) acquireLiveDocMember(conn *wsClient, doc, clientID string) *liveDoc {
	d.liveDocs.mu.Lock()
	defer d.liveDocs.mu.Unlock()
	ld := d.liveDocs.byID[doc]
	if ld == nil || ld.closing || clientID == "" || ld.members[clientID] != conn {
		return nil
	}
	ld.holds++
	return ld
}

func (d *Daemon) handleLiveDocOpen(call appCall, msg *protocol.LiveDocOpenMessage) {
	client := call.client
	requestID := protocol.Deref(msg.RequestID)
	rawHost := strings.TrimSpace(protocol.Deref(msg.Host))
	rawPath := strings.TrimSpace(msg.Path)
	sinceRev := msg.SinceRev
	pendingOpID := strings.TrimSpace(protocol.Deref(msg.PendingOpID))
	profileID, trusted := call.profile, call.trusted
	fail := func(err error) {
		d.sendToClient(client, protocol.LiveDocSnapshotMessage{Event: protocol.EventLiveDocSnapshot, RequestID: msg.RequestID, Error: protocol.Ptr(err.Error())})
	}
	if (rawHost != "" || filepath.IsAbs(rawPath)) && !trusted {
		fail(errors.New("opening a document outside the Notebook requires the authenticated attn app client"))
		return
	}
	backing, err := d.resolveDocBacking(profileID, rawHost, rawPath, "")
	if err != nil {
		fail(err)
		return
	}
	if !trusted && !backing.IsNotebook() {
		fail(errors.New("opening a document outside the Notebook requires the authenticated attn app client"))
		return
	}
	if backing.IsNotebook() {
		d.ensureNotebookWatcher(backing.LocalRoot())
	}
	ld, clientID := d.acquireLiveDoc(backing, client, true)
	if ld == nil || !ld.post(func() { ld.join(clientID, requestID, profileID, sinceRev, pendingOpID) }) {
		fail(errors.New("the daemon is stopping"))
	}
}

func (d *Daemon) registerLiveDocCommands(commands *commandRegistry) {
	onAppCall(commands, protocol.CmdDocumentRefine, besideClient, servedInRecovery, d.handleDocumentRefine)
	onAppCall(commands, protocol.CmdLiveDocOpen, besideClient, servedInRecovery, d.handleLiveDocOpen)
	onAppCall(commands, protocol.CmdDocCollabGet, besideClient, servedInRecovery, d.handleDocCollabGet)
	onAppCall(commands, protocol.CmdDocCollabSet, besideClient, servedInRecovery, d.handleDocCollabSet)
	onAppCall(commands, protocol.CmdDocThreadAct, besideClient, servedInRecovery, d.handleDocThreadAct)
	onAppCall(commands, protocol.CmdDocBlockOpen, besideClient, servedInRecovery, d.handleDocBlockOpen)
	onApp(commands, protocol.CmdDocBlockOp, besideClient, servedInRecovery, d.handleDocBlockOp)
	onApp(commands, protocol.CmdDocBlockComment, besideClient, servedInRecovery, d.handleDocBlockComment)
	onApp(commands, protocol.CmdDocBlockReply, besideClient, servedInRecovery, d.handleDocBlockReply)
	onAppCall(commands, protocol.CmdDocConvert, besideClient, servedInRecovery, d.handleDocConvert)
	onAppCall(commands, protocol.CmdDocCopyToNotebook, besideClient, servedInRecovery, d.handleDocCopyToNotebook)
	onAppCall(commands, protocol.CmdDocExportMarkdown, besideClient, servedInRecovery, d.handleDocExportMarkdown)
	onApp(commands, protocol.CmdLiveDocClose, holdsClientThenQueues, servedInRecovery, d.handleLiveDocClose)
	onApp(commands, protocol.CmdLiveDocOp, holdsClientThenQueues, servedInRecovery, d.handleLiveDocOp)
	onApp(commands, protocol.CmdLiveDocReview, holdsClientThenQueues, servedInRecovery, d.handleLiveDocReview)
	onApp(commands, protocol.CmdLiveDocRevert, holdsClientThenQueues, servedInRecovery, d.handleLiveDocRevert)
	onApp(commands, protocol.CmdLiveDocRefine, holdsClientThenQueues, servedInRecovery, d.handleLiveDocRefine)
	onApp(commands, protocol.CmdLiveDocSuggestion, holdsClientThenQueues, servedInRecovery, d.handleLiveDocSuggestion)
	onApp(commands, protocol.CmdDocBlockClose, holdsClient, servedInRecovery, d.handleDocBlockClose)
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

func (d *Daemon) notifyLiveDocKey(key, content string) {
	d.liveDocs.mu.Lock()
	ld := d.liveDocs.byPath[key]
	if ld != nil && ld.closing {
		ld = nil
	}
	d.liveDocs.mu.Unlock()
	if ld != nil {
		ld.post(func() {
			if ld.loadErr == nil && (content == ld.doc.Text || content == ld.fileText) {
				return
			}
			ld.writeOutNow()
		})
	}
}

func (d *Daemon) notifyOpenLocalLiveDocs(root string, rels []string) {
	if len(rels) == 0 {
		return
	}
	abs := make([]string, len(rels))
	for i, rel := range rels {
		abs[i] = filepath.Join(root, filepath.FromSlash(rel))
	}
	d.liveDocs.mu.Lock()
	var open []*liveDoc
	for path, ld := range d.liveDocs.byPath {
		if !ld.closing && ld.backing.Host() == "" && underAny(path, abs) {
			open = append(open, ld)
		}
	}
	d.liveDocs.mu.Unlock()
	for _, ld := range open {
		ld.post(ld.writeOutNow)
	}
}

func (d *Daemon) withOpenLiveDocBacking(backing docBacking, fn func(ld *liveDoc)) bool {
	ld, _ := d.acquireLiveDoc(backing, nil, false)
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

func (d *Daemon) replaceLiveDocBacking(backing docBacking, replace func(*livedoc.Document) error) error {
	ld, _ := d.acquireLiveDoc(backing, nil, true)
	if ld == nil {
		return errors.New("the daemon is stopping")
	}
	defer d.releaseLiveDoc(ld, "")
	var err error
	if !ld.call(func() {
		if err = ld.loadErr; err != nil {
			return
		}
		if err = ld.syncFile(); err != nil {
			return
		}
		if err = replace(ld.doc); err != nil {
			return
		}
		ld.discard("document was converted")
	}) {
		return errors.New("the document closed")
	}
	return err
}

func (ld *liveDoc) discard(reason string) {
	key := ld.backing.Key()
	ld.stopWriteOut()
	for clientID, conn := range ld.members {
		ld.d.sendToClient(conn, protocol.LiveDocRefusedMessage{
			Event:  protocol.EventLiveDocRefused,
			Doc:    ld.id,
			Client: clientID,
			Error:  reason,
		})
	}
	r := &ld.d.liveDocs
	r.mu.Lock()
	clear(ld.members)
	ld.clients = 0
	if r.byPath[key] == ld {
		delete(r.byPath, key)
	}
	delete(r.byID, ld.id)
	r.mu.Unlock()
	ld.fileRev = ld.textRev
	ld.ended = true
	if err := ld.d.store.DeleteLiveDoc(key); err != nil {
		ld.d.logf("live document %s: delete its row: %v", key, err)
	}
	r.setCollab(ld.backing, nil)
}

func (d *Daemon) changeLiveDocBackingForAgent(backing docBacking, open, requireFileSync bool, change func(ld *liveDoc) error) (string, bool, error) {
	ld, _ := d.acquireLiveDoc(backing, nil, open)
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
		if requireFileSync {
			if err = ld.syncFile(); err != nil {
				return
			}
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

func (d *Daemon) appendLiveJournal(root, rel, date, entry string, by livedoc.Author) (string, bool, error) {
	return d.changeLiveDocBackingForAgent(d.notebookDocBacking(root, rel), false, true, func(ld *liveDoc) error {
		next, err := notebook.AppendedJournal([]byte(ld.doc.Text), true, date, entry)
		if err != nil {
			return err
		}
		op := livedoc.Op{ID: uuid.NewString(), Base: ld.rev, Client: liveDocDaemonClient, Splices: livedoc.Diff(ld.doc.Text, string(next))}
		edit := livedoc.Edit{ID: uuid.NewString(), Author: by, Activity: "Journal entry", At: d.clock.Wall()}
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

func (d *Daemon) liveDocEdited(session protocol.SessionID, filePath string) {
	ext := strings.ToLower(filepath.Ext(strings.TrimSpace(filePath)))
	if ext != ".md" && ext != ".attndoc" {
		return
	}
	row := d.store.Get(session)
	host := ""
	profileID := ""
	if row != nil {
		host = d.machineFor(protocol.Deref(row.Host)).Outpost()
		profileID = row.ProfileID
	}
	backing, err := d.resolveDocBacking(profileID, host, filePath, "")
	if err != nil {
		return
	}
	author := d.sessionAuthor(session)
	key := backing.Key()
	d.liveDocs.mu.Lock()
	open := d.liveDocs.byPath[key]
	if open != nil && open.closing {
		open = nil
	}
	d.liveDocs.mu.Unlock()
	if open != nil && open.post(func() {
		if open.loadErr == nil {
			open.reported(author)
		}
	}) {
		return
	}
	d.life.Go("liveDocEdited", func() {
		has, err := d.store.HasLiveDoc(key)
		if err != nil || !has {
			return
		}
		ld, _ := d.acquireLiveDoc(backing, nil, true)
		if ld == nil {
			return
		}
		ld.call(func() {
			if ld.loadErr == nil {
				ld.reported(author)
			}
		})
		d.releaseLiveDoc(ld, "")
	})
}

// LiveDocForgetTimer forgets the rows of files that went away and came back nowhere.
const LiveDocForgetTimer stepclock.Name = "live-doc-forget"

// LiveDocForgetDelay is how long a gone file's row waits for the file to come back. A rename's two
// halves reach the watcher from one inotify read, at most one watch window (400 ms) apart, and a
// sync can apply them in separate passes; a minute is past both, so only a deletion meets it.
const LiveDocForgetDelay = time.Minute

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
		if ld.backing.LocalRoot() == root && !ld.closing && underAny(path, abs) {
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
		return
	}
	if rel, err := filepath.Rel(root, to); err == nil {
		d.liveDocs.moveCollab(from, d.notebookDocBacking(root, filepath.ToSlash(rel)))
	} else {
		d.liveDocs.deleteCollabKey(from)
	}
}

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
			continue
		}
		d.liveDocs.deleteCollabKey(path)
	}
}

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
