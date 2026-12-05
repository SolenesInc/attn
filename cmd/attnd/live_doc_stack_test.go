package main_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAConfirmedOpSurvivesADaemonKilledBeforeItsWriteOut(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	root := filepath.Join(s.Dir, "notebook")
	if err := os.MkdirAll(root, 0o755); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(root, "plan.md")
	if err := os.WriteFile(path, []byte("one two\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	s.Start()
	app := s.App()
	opened := openLiveDoc(t, app, "plan.md")
	held := liveDocOf(t, opened.Document)

	stopClosing := s.CloseWatchWindows()
	staged := filepath.Join(root, ".plan.md")
	if err := os.WriteFile(staged, []byte("one 2\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(staged, path); err != nil {
		t.Fatal(err)
	}
	outside := testworld.Await(app, protocol.EventLiveDocOps, func(m protocol.LiveDocOpsMessage) bool {
		return m.Doc == protocol.Deref(opened.Doc) && len(m.Entries) == 1 && m.Entries[0].Edit != nil
	}).Entries[0]
	stopClosing()
	var write livedoc.Op
	var by livedoc.Edit
	recode(t, outside.Op, &write)
	recode(t, outside.Edit, &by)
	if err := held.Apply(write, by); err != nil {
		t.Fatal(err)
	}

	app.Send(protocol.LiveDocOpMessage{Cmd: protocol.CmdLiveDocOp, Doc: protocol.Deref(opened.Doc), Op: protocol.LiveDocOp{ID: "typed", Base: outside.Rev, Splices: []protocol.LiveDocSplice{{At: 0, Ins: protocol.Ptr("zero ")}}}})
	confirmed := testworld.Await(app, protocol.EventLiveDocOps, func(m protocol.LiveDocOpsMessage) bool {
		return m.Doc == protocol.Deref(opened.Doc) && len(m.Entries) == 1 && m.Entries[0].Op != nil && m.Entries[0].Op.ID == "typed"
	}).Entries[0]
	var op livedoc.Op
	recode(t, confirmed.Op, &op)
	if err := held.Apply(op, livedoc.ByUser()); err != nil {
		t.Fatal(err)
	}

	s.Kill()
	if on, err := os.ReadFile(path); err != nil || string(on) != "one 2\n" {
		t.Fatalf("before the restart the file holds %q (%v), want the outside write, the op unwritten", on, err)
	}
	s.Start()
	reopened := openLiveDoc(t, s.App(), "plan.md")
	if got := liveDocOf(t, reopened.Document); !reflect.DeepEqual(got, held) {
		t.Fatalf("after the restart the document is\n%+v\nwant the confirmed one\n%+v", got, held)
	}
	if rev := protocol.Deref(reopened.Rev); rev != confirmed.Rev {
		t.Fatalf("after the restart the document is at rev %d, want %d", rev, confirmed.Rev)
	}
	if on, err := os.ReadFile(path); err != nil || string(on) != held.Text {
		t.Fatalf("after the restart the file holds %q (%v), want %q", on, err, held.Text)
	}
	if len(held.Spans) == 0 || len(held.Tombstones) == 0 {
		t.Fatalf("the outside write left no spans or marks to compare: %+v", held)
	}
	t.Logf("op %q confirmed at rev %d survived the kill: %q with spans %+v, marks %+v, edits %+v", op.ID, confirmed.Rev, held.Text, held.Spans, held.Tombstones, held.Edits)
}

func TestAWriteOutCutOffBeforeItsRowIsStoredTakesInItsTextOnce(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	root := filepath.Join(s.Dir, "notebook")
	if err := os.MkdirAll(root, 0o755); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(root, "plan.md")
	if err := os.WriteFile(path, []byte("hello\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	s.StartCrashingAt("live-doc-written")
	app := s.App()
	opened := openLiveDoc(t, app, "plan.md")
	app.Send(protocol.LiveDocOpMessage{Cmd: protocol.CmdLiveDocOp, Doc: protocol.Deref(opened.Doc), Op: protocol.LiveDocOp{ID: "typed", Base: protocol.Deref(opened.Rev), Splices: []protocol.LiveDocSplice{{At: len("hello"), Ins: protocol.Ptr(" world")}}}})
	testworld.Await(app, protocol.EventLiveDocOps, func(m protocol.LiveDocOpsMessage) bool {
		return len(m.Entries) == 1 && m.Entries[0].Op != nil && m.Entries[0].Op.ID == "typed"
	})
	s.AwaitTimer(daemon.LiveDocWriteOutTimer)
	s.Advance(daemon.LiveDocWriteOutDelay)
	s.AwaitCrash()
	if on, err := os.ReadFile(path); err != nil || string(on) != "hello world\n" {
		t.Fatalf("the write-out cut off after writing the file left it holding %q (%v)", on, err)
	}

	s.Start()
	reopened := liveDocOf(t, openLiveDoc(t, s.App(), "plan.md").Document)
	if reopened.Text != "hello world\n" || len(reopened.Edits) != 0 {
		t.Fatalf("after the restart the document holds %q with edits %+v, want the typing once and no outside write", reopened.Text, reopened.Edits)
	}
	if on, err := os.ReadFile(path); err != nil || string(on) != "hello world\n" {
		t.Fatalf("after the restart the file holds %q (%v)", on, err)
	}
}

func openLiveDoc(t *testing.T, p *testworld.Peer, path string) protocol.LiveDocSnapshotMessage {
	t.Helper()
	id := uuid.NewString()
	p.Send(protocol.LiveDocOpenMessage{Cmd: protocol.CmdLiveDocOpen, Path: path, RequestID: protocol.Ptr(id)})
	snap := testworld.Await(p, protocol.EventLiveDocSnapshot, func(m protocol.LiveDocSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == id
	})
	if !snap.Success {
		t.Fatalf("open %s: %s", path, protocol.Deref(snap.Error))
	}
	return snap
}

func liveDocOf(t *testing.T, document *protocol.LiveDocument) *livedoc.Document {
	t.Helper()
	doc := &livedoc.Document{}
	recode(t, document, doc)
	if doc.Edits == nil {
		doc.Edits = map[string]livedoc.Edit{}
	}
	return doc
}

func recode(t *testing.T, from, to any) {
	t.Helper()
	raw, err := json.Marshal(from)
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(raw, to); err != nil {
		t.Fatal(err)
	}
}
