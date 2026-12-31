package daemon_test

import (
	"encoding/json"
	"fmt"
	"math/rand/v2"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// liveEditor models the app's side of a live document: the daemon's entries applied in rev order
// with the kernel, and one op in flight.
type liveEditor struct {
	t         *testing.T
	p         *testworld.Peer
	doc, path string
	client    string
	confirmed *livedoc.Document
	rev       int
}

type liveEntry struct {
	Rev          int                 `json:"rev"`
	Kind         string              `json:"kind"`
	Op           *livedoc.Op         `json:"op"`
	Edit         *livedoc.Edit       `json:"edit"`
	EditID       string              `json:"edit_id"`
	Suggestion   *livedoc.Suggestion `json:"suggestion"`
	SuggestionID string              `json:"suggestion_id"`
}

func liveOpen(t *testing.T, p *testworld.Peer, path string) *liveEditor {
	t.Helper()
	snap := liveAskOpen(p, path)
	if !snap.Success {
		t.Fatalf("open %s: %s", path, protocol.Deref(snap.Error))
	}
	return &liveEditor{t: t, p: p, doc: protocol.Deref(snap.Doc), path: path, client: protocol.Deref(snap.Client), confirmed: liveDocument(t, snap), rev: protocol.Deref(snap.Rev)}
}

func liveAskOpen(p *testworld.Peer, path string) protocol.LiveDocSnapshotMessage {
	p.T.Helper()
	return fsRequest[protocol.LiveDocSnapshotMessage](p, protocol.EventLiveDocSnapshot, func(id *string) any {
		return protocol.LiveDocOpenMessage{Cmd: protocol.CmdLiveDocOpen, Path: path, RequestID: id}
	})
}

func liveDocument(t *testing.T, snap protocol.LiveDocSnapshotMessage) *livedoc.Document {
	t.Helper()
	raw, err := json.Marshal(snap.Document)
	if err != nil {
		t.Fatal(err)
	}
	doc := &livedoc.Document{}
	if err := json.Unmarshal(raw, doc); err != nil {
		t.Fatal(err)
	}
	return doc
}

// next applies the document's next entry and answers it.
func (e *liveEditor) next() liveEntry {
	e.t.Helper()
	msg := testworld.Await(e.p, protocol.EventLiveDocOps, func(m json.RawMessage) bool {
		var ops struct {
			Doc    string `json:"doc"`
			Client string `json:"client"`
		}
		return json.Unmarshal(m, &ops) == nil && ops.Doc == e.doc && ops.Client == e.client
	})
	var ops struct {
		Entries []liveEntry `json:"entries"`
	}
	if err := json.Unmarshal(msg, &ops); err != nil || len(ops.Entries) != 1 {
		e.t.Fatalf("live_doc_ops %s: %v", msg, err)
	}
	entry := ops.Entries[0]
	if entry.Rev != e.rev+1 {
		e.t.Fatalf("%s got rev %d after rev %d", e.client, entry.Rev, e.rev)
	}
	var err error
	switch entry.Kind {
	case "splices":
		by := livedoc.ByUser()
		if entry.Edit != nil {
			by = *entry.Edit
		}
		err = e.confirmed.Apply(*entry.Op, by)
	case "revert":
		_, err = e.confirmed.Revert(entry.EditID)
	case "review":
		err = e.confirmed.Review(entry.EditID)
	case "author":
		edit := e.confirmed.Edits[entry.Edit.ID]
		edit.Author = entry.Edit.Author
		e.confirmed.Edits[edit.ID] = edit
	case "suggest":
		err = e.confirmed.Suggest(*entry.Suggestion)
	case "dismiss":
		e.confirmed.Dismiss(entry.SuggestionID)
	}
	if err != nil {
		e.t.Fatalf("%s could not follow rev %d: %v", e.client, entry.Rev, err)
	}
	e.rev = entry.Rev
	return entry
}

func (e *liveEditor) followTo(rev int) {
	e.t.Helper()
	for e.rev < rev {
		e.next()
	}
}

// send sends splices made against the editor's confirmed text, at its rev.
func (e *liveEditor) send(id string, splices ...livedoc.Splice) {
	e.p.Send(protocol.LiveDocOpMessage{Cmd: protocol.CmdLiveDocOp, Doc: e.doc, Client: e.client, Op: liveWireOp(e.t, livedoc.Op{ID: id, Base: e.rev, Splices: splices})})
}

func liveWireOp(t *testing.T, op livedoc.Op) protocol.LiveDocOp {
	t.Helper()
	raw, err := json.Marshal(op)
	if err != nil {
		t.Fatal(err)
	}
	var out protocol.LiveDocOp
	if err := json.Unmarshal(raw, &out); err != nil {
		t.Fatal(err)
	}
	return out
}

// confirm follows the document until the daemon confirms op id from this editor, and answers its rev.
func (e *liveEditor) confirm(id string) int {
	e.t.Helper()
	for {
		entry := e.next()
		if entry.Op != nil && entry.Op.ID == id && entry.Op.Client == e.client {
			return entry.Rev
		}
	}
}

// closeWritten types a keystroke and closes, and waits until the close has written it out, which
// the daemon does after it evicts the document, and until the watcher has passed that write.
func (e *liveEditor) closeWritten(root string) {
	e.t.Helper()
	id := fmt.Sprintf("typed-%d", e.rev)
	e.send(id, insertAt(len(e.confirmed.Text)-1, " typed"))
	e.confirm(id)
	e.close()
	liveAwaitWrittenOut(e.t, e.p, root, e.path)
	liveAwaitWatcherCaughtUp(e.t, e.p, root)
}

func (e *liveEditor) close() {
	e.p.Send(protocol.LiveDocCloseMessage{Cmd: protocol.CmdLiveDocClose, Doc: e.doc, Client: e.client})
}

func insertAt(at int, text string) livedoc.Splice { return livedoc.Splice{At: at, Ins: text} }

func liveWorld(t *testing.T) (*world, string) {
	t.Helper()
	w := newWorld(t)
	return w, fsNotebookRoot(t, w)
}

func liveAwaitWrittenOut(t *testing.T, p *testworld.Peer, root, path string) {
	t.Helper()
	fsAwaitChanged(p, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "ui" && slices.Contains(m.Paths, path)
	})
}

// liveWrite replaces the file whole, as an editor saving through a rename does, so the watcher never
// reports it half written.
func liveWrite(t *testing.T, path, content string) {
	t.Helper()
	staged := filepath.Join(filepath.Dir(path), ".staged-"+filepath.Base(path))
	fsWriteFile(t, staged, []byte(content))
	if err := os.Rename(staged, path); err != nil {
		t.Fatal(err)
	}
}

// liveAwaitWatcherCaughtUp waits until the Notebook watcher has reported, or taken as attn's own,
// every change made under root before it. It creates a file of its own and waits for the watcher
// to report it, which it does only after the changes it read before it.
func liveAwaitWatcherCaughtUp(t *testing.T, p *testworld.Peer, root string) {
	t.Helper()
	marker, err := os.CreateTemp(root, "caught-up-*")
	if err != nil {
		t.Fatal(err)
	}
	if err := marker.Close(); err != nil {
		t.Fatal(err)
	}
	name := filepath.Base(marker.Name())
	fsAwaitChanged(p, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "external" && slices.Contains(m.Paths, name)
	})
}

func liveFile(t *testing.T, root, path string) string {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join(root, path))
	if err != nil {
		t.Fatal(err)
	}
	return string(raw)
}

func TestTwoEditorsTypingAgainstStaleRevsConvergeAndTheFileHoldsTheText(t *testing.T) {
	w, root := liveWorld(t)
	fsWriteFile(t, filepath.Join(root, "shared.md"), []byte("hello world\n"))
	first, second := liveOpen(t, w.App(), "shared.md"), liveOpen(t, w.App(), "shared.md")
	start := first.rev

	first.send("a1", insertAt(0, "A "))
	first.confirm("a1")
	second.send("b1", insertAt(len("hello world"), "!"))
	second.confirm("b1")
	first.send("a2", insertAt(len("A hello"), ","))
	second.send("b2", insertAt(0, "B "))
	first.confirm("a2")
	second.confirm("b2")
	first.send("a3", insertAt(0, "1"))
	second.send("b3", insertAt(0, "2"))
	first.confirm("a3")
	second.confirm("b3")

	last := start + 6
	first.followTo(last)
	second.followTo(last)
	if first.confirmed.Text != second.confirmed.Text {
		t.Fatalf("the editors diverged: %q and %q", first.confirmed.Text, second.confirmed.Text)
	}
	if got := first.confirmed.Text; got != "12B A hello, world!\n" && got != "21B A hello, world!\n" {
		t.Fatalf("both editors hold %q, want every keystroke once", got)
	}

	w.awaitTimer(daemon.LiveDocWriteOutTimer)
	w.advance(daemon.LiveDocWriteOutDelay)
	liveAwaitWrittenOut(t, first.p, root, "shared.md")
	if got := liveFile(t, root, "shared.md"); got != first.confirmed.Text {
		t.Fatalf("the file holds %q, the document %q", got, first.confirmed.Text)
	}
	t.Logf("two editors sent 6 ops against stale revs %d..%d and converged on %q; the file holds it", start, last, first.confirmed.Text)
}

// Two editors in one app share its connection, as the fullscreen Notebook and an editor tile on the
// same note do: each open is its own client, so both keep an op in flight at once, and closing one
// leaves the other typing.
func TestTwoOpensOnOneConnectionTypeAtOnceAndCloseApart(t *testing.T) {
	w, root := liveWorld(t)
	app := w.App()
	fsWriteFile(t, filepath.Join(root, "shared.md"), []byte("hello world\n"))
	fullscreen, tile := liveOpen(t, app, "shared.md"), liveOpen(t, app, "shared.md")
	if fullscreen.client == tile.client {
		t.Fatalf("both opens are client %q", fullscreen.client)
	}

	fullscreen.send("f1", insertAt(0, "F "))
	tile.send("t1", insertAt(len("hello world"), "!"))
	fullscreen.confirm("f1")
	tile.confirm("t1")
	fullscreen.followTo(tile.rev)
	if fullscreen.confirmed.Text != "F hello world!\n" || tile.confirmed.Text != fullscreen.confirmed.Text {
		t.Fatalf("the opens hold %q and %q, want both keystrokes once", fullscreen.confirmed.Text, tile.confirmed.Text)
	}

	fullscreen.close()
	tile.send("t2", insertAt(0, "T "))
	tile.confirm("t2")
	tile.close()
	liveAwaitWrittenOut(t, app, root, "shared.md")
	if got := liveFile(t, root, "shared.md"); got != "T F hello world!\n" {
		t.Fatalf("after both closed the file holds %q", got)
	}
}

func spanTexts(doc *livedoc.Document, edit string) (written, removed []string) {
	for _, sp := range doc.Spans {
		if sp.Edit == edit {
			written = append(written, doc.Text[sp.Start:sp.End])
		}
	}
	for _, mark := range doc.Tombstones {
		if mark.Edit == edit {
			removed = append(removed, mark.Removed.Text)
		}
	}
	return written, removed
}

func TestAnOutsideWriteIsAnUnreviewedEditOfTheChangedWordsByTheSessionThatReportedIt(t *testing.T) {
	agent := livedoc.Author{Kind: livedoc.AuthorAgent, SessionID: "otter", Harness: "claude", Name: "otter"}
	unknown := livedoc.Author{Kind: livedoc.AuthorUnknown}
	for _, tc := range []struct {
		name   string
		report string
		want   livedoc.Author
	}{
		{"the report arrives before the watcher", "before", agent},
		{"the report arrives after the watcher", "after", agent},
		{"no session reports it", "", unknown},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w, root := liveWorld(t)
			w.closeWatchWindows()
			app, cli := w.App(), w.Client()
			placeSessions(t, w, app, cli, "otter")
			path := filepath.Join(root, "fox.md")
			fsWriteFile(t, path, []byte("The quick brown fox jumps.\n"))
			editor := liveOpen(t, app, "fox.md")

			if tc.report == "before" {
				editFiles(t, w, cli, "otter", path)
			}
			liveWrite(t, path, "The slow brown fox leaps.\n")
			write := editor.next()
			if tc.report == "after" {
				editFiles(t, w, cli, "otter", path)
				if claim := editor.next(); claim.Kind != "author" || claim.Edit.ID != write.Edit.ID {
					t.Fatalf("after the late report the editor got %+v, want the write's edit claimed", claim)
				}
			}

			edit := editor.confirmed.Edits[write.Edit.ID]
			if edit.Author != tc.want || edit.Reviewed {
				t.Fatalf("the outside write is %+v, want an unreviewed edit by %+v", edit, tc.want)
			}
			written, removed := spanTexts(editor.confirmed, edit.ID)
			if !slices.Equal(written, []string{"slow", "leaps"}) || !slices.Equal(removed, []string{"quick", "jumps"}) {
				t.Fatalf("the edit wrote %q and removed %q, want exactly the changed words", written, removed)
			}
			if editor.confirmed.Text != "The slow brown fox leaps.\n" {
				t.Fatalf("the document holds %q", editor.confirmed.Text)
			}
			t.Logf("%s: edit %s by %+v wrote %q, removed %q", tc.name, edit.ID, edit.Author, written, removed)
		})
	}
}

func TestAnOutsideWriteLandingBeforeAPendingWriteOutIsKept(t *testing.T) {
	w, root := liveWorld(t)
	app := w.App()
	path := filepath.Join(root, "race.md")
	fsWriteFile(t, path, []byte("The quick brown fox jumps.\n"))
	editor := liveOpen(t, app, "race.md")

	editor.send("typed", insertAt(0, "Dear reader, "))
	editor.confirm("typed")
	w.awaitTimer(daemon.LiveDocWriteOutTimer)
	liveWrite(t, path, "The slow brown fox jumps.\n")
	w.clock.Fire(daemon.LiveDocWriteOutTimer)

	write := editor.next()
	if write.Edit == nil || write.Edit.Author.Kind != livedoc.AuthorUnknown {
		t.Fatalf("the write-out answered the outside write with %+v, want it reconciled as an outside edit", write)
	}
	liveAwaitWrittenOut(t, app, root, "race.md")
	if got, want := liveFile(t, root, "race.md"), "Dear reader, The slow brown fox jumps.\n"; got != want || editor.confirmed.Text != want {
		t.Fatalf("the file holds %q and the document %q, want both changes: %q", got, editor.confirmed.Text, want)
	}
}

// Every text of the schedules is one word, which a diff never cuts, and attn's writes fail in the rounds that refuse them.
func TestEachTextOfTheUserAndTwoOutsideWritersIsInTheFileOnce(t *testing.T) {
	type round struct {
		outside string
		refused bool
	}
	rounds := []round{{}, {"a", false}, {"a", true}, {"b", false}, {"b", true}, {"ab", false}, {"ab", true}}
	w, root := liveWorld(t)
	app := w.App()
	for i, first := range rounds {
		for j, second := range rounds {
			random := rand.New(rand.NewPCG(uint64(i), uint64(j)))
			withLine := func(text, line string) (string, int) {
				lines := strings.SplitAfter(text, "\n")
				at := len(strings.Join(lines[:random.IntN(len(lines))], ""))
				return text[:at] + line + text[at:], at
			}
			dir := fmt.Sprintf("schedule-%d-%d", i, j)
			path := filepath.Join(root, dir, "note.md")
			fsWriteFile(t, path, []byte("one\ntwo\nthree\n"))
			editor := liveOpen(t, app, dir+"/note.md")
			texts := []string{"one", "two", "three"}
			for n, r := range []round{first, second, {}} {
				typed := fmt.Sprintf("user%d", n)
				texts = append(texts, typed)
				_, at := withLine(editor.confirmed.Text, typed)
				editor.send(typed, insertAt(at, typed+"\n"))
				editor.confirm(typed)
				for _, writer := range r.outside {
					text := fmt.Sprintf("%c%d", writer, n)
					texts = append(texts, text)
					written, _ := withLine(liveFile(t, root, dir+"/note.md"), text+"\n")
					fsWriteFile(t, path, []byte(written))
				}
				mode := os.FileMode(0o755)
				if r.refused {
					mode = 0o555
				}
				if err := os.Chmod(filepath.Dir(path), mode); err != nil {
					t.Fatal(err)
				}
				w.awaitTimer(daemon.LiveDocWriteOutTimer)
				w.clock.Fire(daemon.LiveDocWriteOutTimer)
				if r.outside != "" {
					editor.next()
				}
				if !r.refused {
					liveAwaitWrittenOut(t, app, root, dir+"/note.md")
					continue
				}
				w.awaitTimer(daemon.LiveDocWriteOutTimer)
				if random.IntN(2) == 0 {
					editor.close()
					editor = liveOpen(t, app, dir+"/note.md")
				}
			}
			file := liveFile(t, root, dir+"/note.md")
			for _, text := range texts {
				if n := strings.Count(file, text); n != 1 {
					t.Errorf("after %+v and %+v the file holds %q %d times, want once: %q", first, second, text, n, file)
				}
			}
			if got, want := len(strings.Join(strings.Fields(file), "")), len(strings.Join(texts, "")); got != want {
				t.Errorf("after %+v and %+v the file holds more than %q: %q", first, second, texts, file)
			}
			if file != editor.confirmed.Text {
				t.Errorf("after %+v and %+v the file holds %q and the document %q", first, second, file, editor.confirmed.Text)
			}
		}
	}
}

func TestANoteReopenedBeforeItsFileHoldsAnOutsideWriteKeepsEachTextOnce(t *testing.T) {
	w, root := liveWorld(t)
	app := w.App()
	long := strings.Repeat("long", 10)
	notes := []struct{ name, typed, outside string }{
		{"long-typing.md", "typed" + long, "outside"},
		{"long-outside.md", "typed", "outside" + long},
	}
	for _, note := range notes {
		fsWriteFile(t, filepath.Join(root, note.name), []byte("one\ntwo\nthree\n"))
		editor := liveOpen(t, app, note.name)
		editor.send("typed", insertAt(0, note.typed+"\n"))
		editor.confirm("typed")
		w.awaitTimer(daemon.LiveDocWriteOutTimer)
	}
	if err := os.Chmod(root, 0o555); err != nil {
		t.Fatal(err)
	}
	add := func(name, text string) {
		fsWriteFile(t, filepath.Join(root, name), []byte(liveFile(t, root, name)+text+"\n"))
	}
	for _, note := range notes {
		add(note.name, note.outside)
	}
	w.clock.Fire(daemon.LiveDocWriteOutTimer)
	for range notes {
		testworld.Await(app, protocol.EventLiveDocOps, func(m protocol.LiveDocOpsMessage) bool {
			return len(m.Entries) == 1 && m.Entries[0].Edit != nil
		})
	}
	for _, note := range notes {
		add(note.name, "later")
	}
	w.restart()
	if err := os.Chmod(root, 0o755); err != nil {
		t.Fatal(err)
	}

	app = w.App()
	for _, note := range notes {
		want := note.typed + "\none\ntwo\nthree\n" + note.outside + "\nlater\n"
		if got := liveOpen(t, app, note.name).confirmed.Text; got != want {
			t.Errorf("%s reopened with %q, want each text once: %q", note.name, got, want)
		}
		if got := liveFile(t, root, note.name); got != want {
			t.Errorf("the file of %s holds %q, want each text once: %q", note.name, got, want)
		}
	}
}

func TestAnOutsideWriteOfAFileOutsideTheNotebookReachesItsOpenDocument(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.TrustedApp(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		path := markdownFile(t, w, "plan.md")
		markdownTileDock(t, w, app, "tile-plan", "markdown", path)
		awaitTileContent(app, "tile-plan", path)
		w.awaitArmed(daemon.TileDocumentPollTimer)
		editor := liveOpen(t, app, path)

		const rewritten = "# plan.md, written by another program\n"
		liveWrite(t, path, rewritten)
		w.advance(time.Second)

		write := editor.next()
		if write.Edit == nil || write.Edit.Author.Kind != livedoc.AuthorUnknown || editor.confirmed.Text != rewritten {
			t.Fatalf("the editor got %+v and holds %q, want the outside write as an edit", write, editor.confirmed.Text)
		}
	})
}

func TestReviewAndRevertReachEveryEditorAsEntries(t *testing.T) {
	w, root := liveWorld(t)
	w.closeWatchWindows()
	path := filepath.Join(root, "review.md")
	fsWriteFile(t, path, []byte("one two three\n"))
	first, second := liveOpen(t, w.App(), "review.md"), liveOpen(t, w.App(), "review.md")

	liveWrite(t, path, "one 2 three\n")
	kept := first.next().Edit.ID
	second.next()
	liveWrite(t, path, "one 2 three four\n")
	reverted := first.next().Edit.ID
	second.next()

	first.p.Send(protocol.LiveDocReviewMessage{Cmd: protocol.CmdLiveDocReview, Doc: first.doc, Client: first.client, Edits: []string{kept}})
	first.p.Send(protocol.LiveDocRevertMessage{Cmd: protocol.CmdLiveDocRevert, Doc: first.doc, Client: first.client, Edit: reverted})
	for _, editor := range []*liveEditor{first, second} {
		if review := editor.next(); review.Kind != "review" || review.EditID != kept {
			t.Fatalf("%s got %+v, want the review of %s", editor.client, review, kept)
		}
		if revert := editor.next(); revert.Kind != "revert" || revert.EditID != reverted {
			t.Fatalf("%s got %+v, want the revert of %s", editor.client, revert, reverted)
		}
		if editor.confirmed.Text != "one 2 three\n" || !editor.confirmed.Edits[kept].Reviewed {
			t.Fatalf("%s holds %q with edits %+v", editor.client, editor.confirmed.Text, editor.confirmed.Edits)
		}
		if _, removed := spanTexts(editor.confirmed, kept); len(removed) != 0 {
			t.Fatalf("%s still keeps %q the reviewed edit removed", editor.client, removed)
		}
	}

	first.p.Send(protocol.LiveDocRevertMessage{Cmd: protocol.CmdLiveDocRevert, Doc: first.doc, Client: first.client, Edit: kept})
	refused := testworld.Await(first.p, protocol.EventLiveDocRefused, func(m protocol.LiveDocRefusedMessage) bool {
		return m.Doc == first.doc && m.Client == first.client
	})
	t.Logf("reverting the reviewed edit was refused: %s", refused.Error)
}

func diagLiveDocs(t *testing.T, vars string) int {
	t.Helper()
	resp, err := http.Get(vars)
	if err != nil {
		t.Fatalf("read %s: %v", vars, err)
	}
	defer resp.Body.Close()
	var reported struct {
		LiveDocs *int `json:"live_docs"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&reported); err != nil || reported.LiveDocs == nil {
		t.Fatalf("decode live_docs from %s: %v", vars, err)
	}
	return *reported.LiveDocs
}

func TestDroppingAConnectionWritesOutAndEvictsItsDocuments(t *testing.T) {
	w := newWorldServingDiagnostics(t, "127.0.0.1")
	root := fsNotebookRoot(t, w)
	vars := diagVars(w.diagPort)
	fsWriteFile(t, filepath.Join(root, "a.md"), []byte("alpha\n"))
	fsWriteFile(t, filepath.Join(root, "b.md"), []byte("beta\n"))
	app, observer := w.App(), w.App()
	for _, path := range []string{"a.md", "b.md"} {
		editor := liveOpen(t, app, path)
		editor.send("typed", insertAt(0, "typed "))
		editor.confirm("typed")
	}
	if open := diagLiveDocs(t, vars); open != 2 {
		t.Fatalf("with two documents open diag reports live_docs %d", open)
	}

	app.Close()
	liveAwaitWrittenOut(t, observer, root, "a.md")
	liveAwaitWrittenOut(t, observer, root, "b.md")
	if open := diagLiveDocs(t, vars); open != 0 {
		t.Fatalf("after the connection dropped diag reports live_docs %d", open)
	}
	if a, b := liveFile(t, root, "a.md"), liveFile(t, root, "b.md"); a != "typed alpha\n" || b != "typed beta\n" {
		t.Fatalf("the dropped editor's typing was not written out: %q, %q", a, b)
	}
}

func TestAJournalEntryIsAnOpOnAnOpenJournalAndAPlainWriteOtherwise(t *testing.T) {
	w := newWorldServingDiagnostics(t, "127.0.0.1")
	root := fsNotebookRoot(t, w)
	vars := diagVars(w.diagPort)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "otter")
	if _, err := cli.AppendJournal("otter", "2026-07-05", "first entry"); err != nil {
		t.Fatal(err)
	}
	editor := liveOpen(t, app, "journal/2026-07-05.md")

	if _, err := cli.AppendJournal("otter", "2026-07-05", "second entry"); err != nil {
		t.Fatal(err)
	}
	if got := liveFile(t, root, "journal/2026-07-05.md"); !strings.Contains(got, "second entry") {
		t.Fatalf("the entry on the open journal answered before its file held it: %q", got)
	}
	entry := editor.next()
	if entry.Edit == nil || entry.Edit.Author.SessionID != "otter" || entry.Edit.Activity != "Journal entry" {
		t.Fatalf("the entry on the open journal arrived as %+v, want an op by otter", entry)
	}
	if written, _ := spanTexts(editor.confirmed, entry.Edit.ID); len(written) != 1 || written[0] != "\nsecond entry\n" {
		t.Fatalf("otter's span covers %q", written)
	}
	editor.close()
	liveAwaitWrittenOut(t, app, root, "journal/2026-07-05.md")

	if _, err := cli.AppendJournal("otter", "2026-07-05", "third entry"); err != nil {
		t.Fatal(err)
	}
	if open := diagLiveDocs(t, vars); open != 0 {
		t.Fatalf("after an entry on the closed journal diag reports live_docs %d", open)
	}
	if got := liveFile(t, root, "journal/2026-07-05.md"); !strings.Contains(got, "first entry") || !strings.Contains(got, "second entry") || !strings.Contains(got, "third entry") {
		t.Fatalf("the journal holds %q", got)
	}
}

func TestAnAgentsAppliedNotebookEditIsInTheFileWhenItAnswersAndLeavesNoDocumentOpen(t *testing.T) {
	w := newWorldServingDiagnostics(t, "127.0.0.1")
	root := fsNotebookRoot(t, w)
	vars := diagVars(w.diagPort)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "otter")
	setSetting(t, app, "notebook.agent_edits", "apply_all")
	path := filepath.Join(root, "fox.md")
	fsWriteFile(t, path, []byte("The quick brown fox jumps.\n"))
	startDocCollab(t, w.TrustedApp(), path, "", []protocol.SessionID{"otter"}, "")
	edit := func(old, replacement, want string) {
		t.Helper()
		var answer protocol.DocEditResult
		if err := cli.RunCommand("doc edit", "otter", map[string]any{"path": path, "old": old, "new": replacement}, &answer); err != nil {
			t.Fatalf("doc edit %q: %v", old, err)
		}
		if answer.Outcome != "applied" || answer.Path != "fox.md" {
			t.Fatalf("doc edit %q answered %+v, want applied to fox.md", old, answer)
		}
		if got := liveFile(t, root, "fox.md"); got != want {
			t.Fatalf("doc edit %q answered applied while the file held %q, want %q", old, got, want)
		}
	}

	edit("quick", "slow", "The slow brown fox jumps.\n")
	if open := diagLiveDocs(t, vars); open != 0 {
		t.Fatalf("after an edit of the closed note diag reports live_docs %d", open)
	}

	editor := liveOpen(t, app, "fox.md")
	edit("jumps", "leaps", "The slow brown fox leaps.\n")
	entry := editor.next()
	if entry.Edit == nil || entry.Edit.Author.SessionID != "otter" || entry.Edit.Activity != "Doc edit" || entry.Edit.Reviewed {
		t.Fatalf("the edit of the open note reached its editor as %+v, want an unreviewed doc edit by otter", entry)
	}
	if written, _ := spanTexts(editor.confirmed, entry.Edit.ID); !slices.Equal(written, []string{"leaps"}) {
		t.Fatalf("otter's edit wrote %q, want leaps", written)
	}
}

func TestAnAgentsNotebookEditOfTheUsersTextWaitsAsASuggestionUnderTheDefaultPolicy(t *testing.T) {
	w := newWorld(t)
	root := fsNotebookRoot(t, w)
	cli := w.Client()
	placeSessions(t, w, w.App(), cli, "otter")
	path := filepath.Join(root, "fox.md")
	fsWriteFile(t, path, []byte("The quick brown fox jumps.\n"))
	startDocCollab(t, w.TrustedApp(), path, "", []protocol.SessionID{"otter"}, "")

	var answer protocol.DocEditResult
	if err := cli.RunCommand("doc edit", "otter", map[string]any{"path": path, "old": "quick", "new": "slow"}, &answer); err != nil {
		t.Fatalf("doc edit: %v", err)
	}
	if answer.Outcome != "suggested" || answer.Path != "fox.md" {
		t.Fatalf("doc edit of the user's text answered %+v, want a suggestion in fox.md", answer)
	}
	if got := liveFile(t, root, "fox.md"); got != "The quick brown fox jumps.\n" {
		t.Fatalf("the suggestion changed the user's file to %q", got)
	}
}

func TestAClosedDocumentKeepsItsAttributionOnlyWithItsFile(t *testing.T) {
	w, root := liveWorld(t)
	w.closeWatchWindows()
	app := w.App()
	plain, kept := filepath.Join(root, "plain.md"), filepath.Join(root, "kept.md")
	fsWriteFile(t, plain, []byte("nobody else wrote here\n"))
	fsWriteFile(t, kept, []byte("one two\n"))
	liveAwaitWatcherCaughtUp(t, app, root)

	liveOpen(t, app, "plain.md").closeWritten(root)
	liveWrite(t, plain, "written while closed\n")
	fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Origin == "external" && slices.Contains(m.Paths, "plain.md")
	})
	if reopened := liveOpen(t, app, "plain.md"); len(reopened.confirmed.Edits) != 0 {
		t.Fatalf("a document closed with no attribution came back with edits %+v", reopened.confirmed.Edits)
	}

	editor := liveOpen(t, app, "kept.md")
	liveWrite(t, kept, "one 2\n")
	edit := editor.next().Edit.ID
	editor.close()
	reopened := liveOpen(t, app, "kept.md")
	if reopened.confirmed.Edits[edit].ID != edit {
		t.Fatalf("the reopened document lost edit %s: %+v", edit, reopened.confirmed.Edits)
	}
	reopened.closeWritten(root)

	if err := os.Rename(kept, filepath.Join(root, "moved.md")); err != nil {
		t.Fatal(err)
	}
	fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Origin == "external" && slices.Contains(m.Paths, "moved.md")
	})
	moved := liveOpen(t, app, "moved.md")
	if moved.confirmed.Edits[edit].ID != edit {
		t.Fatalf("the renamed document lost edit %s: %+v", edit, moved.confirmed.Edits)
	}
	moved.closeWritten(root)

	trash := filepath.Join(w.Dir, "notebook-trash")
	trashed := func() {
		t.Helper()
		if err := os.MkdirAll(trash, 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.Rename(filepath.Join(root, "moved.md"), filepath.Join(trash, "moved.md")); err != nil {
			t.Fatal(err)
		}
		fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
			return m.Origin == "external" && slices.Contains(m.Paths, "moved.md")
		})
	}
	restored := func() *liveEditor {
		t.Helper()
		w.advance(selfWriteMemory)
		if err := os.Rename(filepath.Join(trash, "moved.md"), filepath.Join(root, "moved.md")); err != nil {
			t.Fatal(err)
		}
		fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
			return m.Origin == "external" && slices.Contains(m.Paths, "moved.md")
		})
		return liveOpen(t, app, "moved.md")
	}

	trashed()
	back := restored()
	if back.confirmed.Edits[edit].ID != edit {
		t.Fatalf("a document restored from the trash lost edit %s: %+v", edit, back.confirmed.Edits)
	}
	back.closeWritten(root)

	trashed()
	w.advance(daemon.LiveDocForgetDelay)
	if late := restored(); len(late.confirmed.Edits) != 0 {
		t.Fatalf("a document restored after its row was forgotten came back with edits %+v", late.confirmed.Edits)
	}
}

// selfWriteMemory is past how long the Notebook watcher takes a file holding the daemon's last write
// for that write, so a file restored with the same text reaches the watcher.
const selfWriteMemory = 5 * time.Second

func TestTypingTheDaemonCouldNotWriteOutSurvivesTheClose(t *testing.T) {
	w, root := liveWorld(t)
	app := w.App()
	full := strings.Repeat("a", fsdoc.MaxFileSize-10) + "\n"
	fsWriteFile(t, filepath.Join(root, "full.md"), []byte(full))
	editor := liveOpen(t, app, "full.md")
	editor.send("typed", insertAt(0, strings.Repeat("b", 60)))
	editor.confirm("typed")
	editor.close()

	reopened := liveOpen(t, app, "full.md")
	if want := strings.Repeat("b", 60) + full; reopened.confirmed.Text != want {
		t.Fatalf("after a close whose write-out failed the document holds %d bytes, want the %d with the typing", len(reopened.confirmed.Text), len(want))
	}
}

func TestTypingAfterAWriteOutWhoseRowWasNotStoredIsNotAnOutsideEdit(t *testing.T) {
	w, root := liveWorld(t)
	w.closeWatchWindows()
	app := w.App()
	fsWriteFile(t, filepath.Join(root, "row.md"), []byte("hello\n"))
	liveAwaitWatcherCaughtUp(t, app, root)
	editor := liveOpen(t, app, "row.md")
	editor.send("typed", insertAt(len("hello"), " world"))
	editor.confirm("typed")
	w.awaitTimer(daemon.LiveDocWriteOutTimer)
	restore := w.RefuseDatabaseCommits()
	w.advance(daemon.LiveDocWriteOutDelay)
	liveAwaitWrittenOut(t, app, root, "row.md")
	restore()
	if got := liveFile(t, root, "row.md"); got != "hello world\n" {
		t.Fatalf("the write-out whose row was refused left the file holding %q", got)
	}

	editor.send("more", insertAt(len("hello world"), "!"))
	editor.confirm("more")
	w.awaitTimer(daemon.LiveDocWriteOutTimer)
	w.advance(daemon.LiveDocWriteOutDelay)
	liveAwaitWrittenOut(t, app, root, "row.md")
	now := liveOpen(t, app, "row.md").confirmed
	if now.Text != "hello world!\n" || len(now.Edits) != 0 {
		t.Fatalf("after more typing the document holds %q with edits %+v, want the typing once and no outside edit", now.Text, now.Edits)
	}
	if got := liveFile(t, root, "row.md"); got != now.Text {
		t.Fatalf("the file holds %q, want %q", got, now.Text)
	}
}

func TestAnOpenDocumentFollowsItsFileWhenItIsRenamed(t *testing.T) {
	w, root := liveWorld(t)
	w.closeWatchWindows()
	app := w.App()
	fsWriteFile(t, filepath.Join(root, "draft.md"), []byte("draft\n"))
	editor := liveOpen(t, app, "draft.md")

	if err := os.Rename(filepath.Join(root, "draft.md"), filepath.Join(root, "final.md")); err != nil {
		t.Fatal(err)
	}
	moved := testworld.Await(app, protocol.EventLiveDocSnapshot, func(m protocol.LiveDocSnapshotMessage) bool {
		return protocol.Deref(m.Doc) == editor.doc && m.RequestID == nil
	})
	if protocol.Deref(moved.Path) != "final.md" || protocol.Deref(moved.Rev) != editor.rev {
		t.Fatalf("after the rename the editor got %+v, want final.md at rev %d", moved, editor.rev)
	}
	editor.send("typed", insertAt(0, "final "))
	editor.confirm("typed")
	editor.close()
	liveAwaitWrittenOut(t, app, root, "final.md")
	if got := liveFile(t, root, "final.md"); got != "final draft\n" {
		t.Fatalf("final.md holds %q", got)
	}
}

func TestDocumentRefineAnswersWithoutAnOpenLiveDoc(t *testing.T) {
	w := newTitlingWorld(t, fakeagent.Claude)
	app := w.TrustedApp()
	setSetting(t, app, "model_calls.agent", "claude")
	var seenPrompts []string
	var mode string
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		seenPrompts = append(seenPrompts, task.Prompt)
		switch mode {
		case "ok":
			task.Answer(`{"alternatives":["Crisp line.","Shorter line."]}`)
		case "fail":
			task.Fail("model exploded")
		}
	})
	send := func(msg protocol.DocumentRefineMessage) protocol.DocumentRefineResultMessage {
		return fsRequest[protocol.DocumentRefineResultMessage](app, protocol.EventDocumentRefineResult, func(id *string) any {
			msg.Cmd = protocol.CmdDocumentRefine
			msg.RequestID = *id
			return msg
		})
	}
	for _, tc := range []struct {
		name    string
		action  protocol.LiveDocRefineAction
		ask     string
		passage string
		wantErr string
	}{
		{name: "unknown action", action: "bogus", passage: "hello", wantErr: "not a refinement"},
		{name: "empty ask", action: protocol.LiveDocRefineActionAsk, ask: "   ", passage: "hello", wantErr: "needs the words"},
		{name: "blank passage", action: protocol.LiveDocRefineActionTighten, passage: " \n ", wantErr: "needs a passage"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			res := send(protocol.DocumentRefineMessage{
				Action:  tc.action,
				Ask:     protocol.Ptr(tc.ask),
				Passage: tc.passage,
			})
			if res.Ok || !strings.Contains(protocol.Deref(res.Error), tc.wantErr) {
				t.Fatalf("got ok=%v err=%q, want failure containing %q", res.Ok, protocol.Deref(res.Error), tc.wantErr)
			}
		})
	}

	mode = "ok"
	res := send(protocol.DocumentRefineMessage{
		Action:  protocol.LiveDocRefineActionAsk,
		Ask:     protocol.Ptr("make it punchy"),
		Before:  "Lead context.",
		Passage: "Very wordy target passage.",
		After:   "Trailing context.",
	})
	if !res.Ok || !slices.Equal(res.Alternatives, []string{"Crisp line.", "Shorter line."}) {
		t.Fatalf("got ok=%v alts=%v err=%q", res.Ok, res.Alternatives, protocol.Deref(res.Error))
	}
	if len(seenPrompts) != 1 {
		t.Fatalf("expected 1 headless prompt, got %d", len(seenPrompts))
	}
	for _, want := range []string{"make it punchy", "Lead context.", "Very wordy target passage.", "Trailing context."} {
		if !strings.Contains(seenPrompts[0], want) {
			t.Fatalf("headless prompt missing %q:\n%s", want, seenPrompts[0])
		}
	}

	mode = "fail"
	failed := send(protocol.DocumentRefineMessage{
		Action:  protocol.LiveDocRefineActionTighten,
		Passage: "Fail this once.",
	})
	if failed.Ok || !strings.Contains(protocol.Deref(failed.Error), "model exploded") {
		t.Fatalf("got ok=%v err=%q, want failure containing model exploded", failed.Ok, protocol.Deref(failed.Error))
	}

	mode = "ok"
	afterFail := send(protocol.DocumentRefineMessage{
		Action:  protocol.LiveDocRefineActionTighten,
		Passage: "Slot released.",
	})
	if !afterFail.Ok {
		t.Fatalf("follow-up refine failed after prior error: %q", protocol.Deref(afterFail.Error))
	}
}

func TestLiveDocOpIDDedupAcrossWriteOutReconnectAndRestart(t *testing.T) {
	w, root := liveWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "otter")
	path := filepath.Join(root, "dedup.md")
	fsWriteFile(t, path, []byte("hello\n"))
	startDocCollab(t, w.TrustedApp(), path, "", []protocol.SessionID{"otter"}, "")

	editor := liveOpen(t, app, "dedup.md")
	startRev := editor.rev
	editor.send("op-dedup-1", insertAt(len("hello"), " world"))
	rev1 := editor.confirm("op-dedup-1")

	w.awaitTimer(daemon.LiveDocWriteOutTimer)
	w.advance(daemon.LiveDocWriteOutDelay)
	liveAwaitWrittenOut(t, app, root, "dedup.md")

	app2 := w.App()
	snap := fsRequest[protocol.LiveDocSnapshotMessage](app2, protocol.EventLiveDocSnapshot, func(id *string) any {
		return protocol.LiveDocOpenMessage{
			Cmd:         protocol.CmdLiveDocOpen,
			Path:        "dedup.md",
			RequestID:   id,
			SinceRev:    protocol.Ptr(startRev),
			PendingOpID: protocol.Ptr("op-dedup-1"),
		}
	})
	if !snap.Success || !protocol.Deref(snap.PendingOpApplied) {
		t.Fatalf("reopen after writeOut did not report pending_op_applied=true: %+v", snap)
	}
	if len(snap.SinceEntries) != 1 || snap.SinceEntries[0].Rev != rev1 || snap.SinceEntries[0].Op == nil || snap.SinceEntries[0].Op.ID != "op-dedup-1" {
		t.Fatalf("reopen since_entries = %+v, want rev %d op-dedup-1", snap.SinceEntries, rev1)
	}

	unseen := fsRequest[protocol.LiveDocSnapshotMessage](app2, protocol.EventLiveDocSnapshot, func(id *string) any {
		return protocol.LiveDocOpenMessage{
			Cmd:         protocol.CmdLiveDocOpen,
			Path:        "dedup.md",
			RequestID:   id,
			PendingOpID: protocol.Ptr("op-never-sent"),
		}
	})
	if !unseen.Success || unseen.PendingOpApplied == nil || *unseen.PendingOpApplied {
		t.Fatalf("reopen for unseen op reported pending_op_applied=%v, want false", unseen.PendingOpApplied)
	}

	w.restart()
	app3 := w.App()
	afterRestart := fsRequest[protocol.LiveDocSnapshotMessage](app3, protocol.EventLiveDocSnapshot, func(id *string) any {
		return protocol.LiveDocOpenMessage{
			Cmd:         protocol.CmdLiveDocOpen,
			Path:        "dedup.md",
			RequestID:   id,
			PendingOpID: protocol.Ptr("op-dedup-1"),
		}
	})
	if !afterRestart.Success || !protocol.Deref(afterRestart.PendingOpApplied) {
		t.Fatalf("after restart pending_op_applied=%v, want true", afterRestart.PendingOpApplied)
	}
	app3.Send(protocol.LiveDocOpMessage{
		Cmd:    protocol.CmdLiveDocOp,
		Doc:    protocol.Deref(afterRestart.Doc),
		Client: protocol.Deref(afterRestart.Client),
		Op:     liveWireOp(t, livedoc.Op{ID: "op-dedup-1", Base: protocol.Deref(afterRestart.Rev), Splices: []livedoc.Splice{insertAt(len("hello"), " world")}}),
	})
	dedup := testworld.Await(app3, protocol.EventLiveDocOps, func(m protocol.LiveDocOpsMessage) bool {
		return m.Doc == protocol.Deref(afterRestart.Doc) && m.Client == protocol.Deref(afterRestart.Client) && len(m.Entries) == 1 && m.Entries[0].Op != nil && m.Entries[0].Op.ID == "op-dedup-1"
	})
	if dedup.Entries[0].Rev != rev1 {
		t.Fatalf("replayed op-dedup-1 returned rev %d, want existing rev %d", dedup.Entries[0].Rev, rev1)
	}
	if got := liveFile(t, root, "dedup.md"); got != "hello world\n" {
		t.Fatalf("replayed op-dedup-1 duplicated text on disk: %q", got)
	}
}

func TestLiveDocOpIDDedupAfterCleanCloseAndRestart(t *testing.T) {
	w, root := liveWorld(t)
	app := w.App()
	path := filepath.Join(root, "clean-dedup.md")
	fsWriteFile(t, path, []byte("hello\n"))

	editor := liveOpen(t, app, "clean-dedup.md")
	editor.send("op-clean-1", insertAt(len("hello"), " world"))
	rev1 := editor.confirm("op-clean-1")
	editor.close()
	liveAwaitWrittenOut(t, app, root, "clean-dedup.md")
	if got := liveFile(t, root, "clean-dedup.md"); got != "hello world\n" {
		t.Fatalf("after clean close file holds %q", got)
	}

	w.restart()
	app2 := w.App()
	reopened := fsRequest[protocol.LiveDocSnapshotMessage](app2, protocol.EventLiveDocSnapshot, func(id *string) any {
		return protocol.LiveDocOpenMessage{
			Cmd:         protocol.CmdLiveDocOpen,
			Path:        "clean-dedup.md",
			RequestID:   id,
			SinceRev:    protocol.Ptr(0),
			PendingOpID: protocol.Ptr("op-clean-1"),
		}
	})
	if !reopened.Success || !protocol.Deref(reopened.PendingOpApplied) {
		t.Fatalf("reopen after clean close + restart did not report pending_op_applied=true: %+v", reopened)
	}
	if len(reopened.SinceEntries) != 0 {
		t.Fatalf("reopen across clean close should not serve stale since_entries, got %+v", reopened.SinceEntries)
	}

	docID := protocol.Deref(reopened.Doc)
	clientID := protocol.Deref(reopened.Client)
	baseRev := protocol.Deref(reopened.Rev)
	app2.Send(protocol.LiveDocOpMessage{
		Cmd:    protocol.CmdLiveDocOp,
		Doc:    docID,
		Client: clientID,
		Op:     liveWireOp(t, livedoc.Op{ID: "op-clean-1", Base: baseRev, Splices: []livedoc.Splice{insertAt(len("hello"), " world")}}),
	})
	dedup := testworld.Await(app2, protocol.EventLiveDocOps, func(m protocol.LiveDocOpsMessage) bool {
		return m.Doc == docID && m.Client == clientID && len(m.Entries) == 1 && m.Entries[0].Op != nil && m.Entries[0].Op.ID == "op-clean-1"
	})
	if dedup.Entries[0].Rev != rev1 {
		t.Fatalf("replayed op-clean-1 returned rev %d, want existing rev %d", dedup.Entries[0].Rev, rev1)
	}
	if got := liveFile(t, root, "clean-dedup.md"); got != "hello world\n" {
		t.Fatalf("replayed op-clean-1 duplicated text on disk: %q", got)
	}

	app2.Send(protocol.LiveDocOpMessage{
		Cmd:    protocol.CmdLiveDocOp,
		Doc:    docID,
		Client: clientID,
		Op:     liveWireOp(t, livedoc.Op{ID: "op-clean-2", Base: baseRev, Splices: []livedoc.Splice{insertAt(len("hello world"), "!")}}),
	})
	nextEntry := testworld.Await(app2, protocol.EventLiveDocOps, func(m protocol.LiveDocOpsMessage) bool {
		return m.Doc == docID && m.Client == clientID && len(m.Entries) == 1 && m.Entries[0].Op != nil && m.Entries[0].Op.ID == "op-clean-2"
	})
	if nextEntry.Entries[0].Rev <= baseRev {
		t.Fatalf("new op after clean close + restart got rev %d, want > %d", nextEntry.Entries[0].Rev, baseRev)
	}
	app2.Send(protocol.LiveDocCloseMessage{Cmd: protocol.CmdLiveDocClose, Doc: docID, Client: clientID})
	liveAwaitWrittenOut(t, app2, root, "clean-dedup.md")
	if got := liveFile(t, root, "clean-dedup.md"); got != "hello world!\n" {
		t.Fatalf("new op after clean close + restart left %q on disk, want %q", got, "hello world!\n")
	}
}

func TestTypingSentAfterAProfileSwitchReachesTheDocumentItWasTypedIn(t *testing.T) {
	w, root := liveWorld(t)
	fsWriteFile(t, filepath.Join(root, "draft.md"), []byte("start\n"))
	stays, app := w.TrustedApp(), w.TrustedApp()
	side := createProfile(stays, "Side")
	editor := liveOpen(t, app, "draft.md")
	editor.send("before", insertAt(5, " one"))

	selectProfile(app, string(side.ID))
	editor.confirm("before")
	editor.send("after", insertAt(9, " two"))
	editor.confirm("after")
	editor.close()

	liveAwaitWrittenOut(t, stays, root, "draft.md")
	if got := liveFile(t, root, "draft.md"); got != "start one two\n" {
		t.Errorf("draft.md holds %q, want both edits", got)
	}
}
