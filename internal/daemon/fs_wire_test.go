package daemon_test

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func fsRequest[T any](p *testworld.Peer, event string, cmd func(requestID *string) any) T {
	p.T.Helper()
	id := uuid.NewString()
	p.Send(cmd(protocol.Ptr(id)))
	raw := testworld.Await(p, event, func(m json.RawMessage) bool {
		var answer struct {
			RequestID string `json:"request_id"`
		}
		return json.Unmarshal(m, &answer) == nil && answer.RequestID == id
	})
	var result T
	if err := json.Unmarshal(raw, &result); err != nil {
		p.T.Fatalf("decode %s: %v", event, err)
	}
	return result
}

func fsRoot(root string) *string {
	if root == "" {
		return nil
	}
	return protocol.Ptr(root)
}

func fsAskWrite(p *testworld.Peer, root, path, content, baseHash string) protocol.FsWriteResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsWriteResultMessage](p, protocol.EventFsWriteResult, func(id *string) any {
		msg := protocol.FsWriteMessage{Cmd: protocol.CmdFsWrite, RequestID: id, Path: path, Content: content, Root: fsRoot(root)}
		if baseHash != "" {
			msg.BaseHash = protocol.Ptr(baseHash)
		}
		return msg
	})
}

func fsAskRead(p *testworld.Peer, root, path string) protocol.FsReadResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsReadResultMessage](p, protocol.EventFsReadResult, func(id *string) any {
		return protocol.FsReadMessage{Cmd: protocol.CmdFsRead, RequestID: id, Path: path, Root: fsRoot(root)}
	})
}

func fsAskList(p *testworld.Peer, root, path string) protocol.FsListResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsListResultMessage](p, protocol.EventFsListResult, func(id *string) any {
		return protocol.FsListMessage{Cmd: protocol.CmdFsList, RequestID: id, Path: protocol.Ptr(path), Root: fsRoot(root)}
	})
}

func fsAskExists(p *testworld.Peer, path string) protocol.FsExistsResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsExistsResultMessage](p, protocol.EventFsExistsResult, func(id *string) any {
		return protocol.FsExistsMessage{Cmd: protocol.CmdFsExists, RequestID: id, Path: path}
	})
}

func fsAwaitChanged(p *testworld.Peer, match func(protocol.FsChangedMessage) bool) protocol.FsChangedMessage {
	p.T.Helper()
	return testworld.Await(p, protocol.EventFsChanged, match)
}

func fsDir(t *testing.T, name string) string {
	t.Helper()
	base, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(base, name)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	return dir
}

func fsNotebookRoot(t *testing.T, w *world) string {
	t.Helper()
	root := filepath.Join(w.Dir, "notebook")
	if err := os.MkdirAll(root, 0o755); err != nil {
		t.Fatal(err)
	}
	return root
}

func fsWriteFile(t *testing.T, path string, content []byte) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, content, 0o644); err != nil {
		t.Fatal(err)
	}
}

func newFsWorld(t *testing.T) *world {
	t.Helper()
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", "fs-browser-host-token")
	w := newWorld(t)
	w.closeWatchWindows()
	return w
}

func fsRemotePeer(w *world) *testworld.Peer {
	w.T.Helper()
	remote := w.Connect(helloWithToken(protocol.Ptr(config.ClientToken())), nil)
	testworld.Await[protocol.InitialStateMessage](remote, protocol.EventInitialState, nil)
	return remote
}

func TestNotebookFileCommandsRoundTripThroughTheApp(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	root := fsNotebookRoot(t, w)

	created := fsAskWrite(app, "", "/notes/todo.txt", "buy milk", "")
	if !created.Success || created.Result == nil || created.Result.Conflict || created.Result.Hash == nil || created.Result.Path != "notes/todo.txt" {
		t.Fatalf("writing /notes/todo.txt = %+v (%s), want it saved at notes/todo.txt with a hash", created.Result, protocol.Deref(created.Error))
	}
	hash := *created.Result.Hash

	if top := fsAskList(app, "", ""); !top.Success || !slices.ContainsFunc(top.Entries, func(e protocol.FsEntry) bool { return e.Name == "notes" && e.IsDir }) {
		t.Fatalf("listing the root = %+v, want the notes directory among them", top.Entries)
	}
	if notes := fsAskList(app, "", "notes"); !notes.Success || len(notes.Entries) != 1 || notes.Entries[0].Path != "notes/todo.txt" ||
		notes.Entries[0].IsDir || notes.Entries[0].Size != len("buy milk") || notes.Entries[0].Modified == nil {
		t.Fatalf("listing notes = %+v", notes.Entries)
	}
	if read := fsAskRead(app, "", "notes/todo.txt"); !read.Success || read.Result == nil || read.Result.Content != "buy milk" || read.Result.Hash != hash {
		t.Fatalf("reading notes/todo.txt = %+v, want the content and the write's hash", read.Result)
	}
	if missing := fsAskRead(app, "", "nope.txt"); missing.Success || missing.Error == nil {
		t.Fatalf("reading a missing file = %+v, want a failure", missing)
	}
	fsWriteFile(t, filepath.Join(root, "attachments", "too-large.txt"), bytes.Repeat([]byte("x"), fsdoc.MaxFileSize+1))
	if oversized := fsAskRead(app, "", "attachments/too-large.txt"); oversized.Success || !strings.Contains(protocol.Deref(oversized.Error), "read cap") {
		t.Fatalf("reading a file over the read cap = %+v (%s)", oversized.Result, protocol.Deref(oversized.Error))
	}

	for _, c := range []struct {
		path   string
		ok     bool
		exists bool
	}{{"/notes/todo.txt", true, true}, {"/notes/missing.txt", true, false}, {".secret", false, false}} {
		got := fsAskExists(app, c.path)
		if got.Success != c.ok || (c.ok && (got.Result == nil || got.Result.Exists != c.exists)) || (!c.ok && got.Error == nil) {
			t.Errorf("exists %s = %+v (%s), want success=%v exists=%v", c.path, got.Result, protocol.Deref(got.Error), c.ok, c.exists)
		}
	}

	many := fsRequest[protocol.FsExistsManyResultMessage](app, protocol.EventFsExistsManyResult, func(id *string) any {
		return protocol.FsExistsManyMessage{Cmd: protocol.CmdFsExistsMany, RequestID: id, Paths: []string{"/notes/todo.txt", "/notes/missing.txt", ".secret"}}
	})
	if want := []protocol.FsExistsResult{{Path: "/notes/todo.txt", Exists: true}, {Path: "/notes/missing.txt", Exists: false}}; !many.Success || !slices.Equal(many.Results, want) {
		t.Errorf("exists many = %+v (%s), want %+v with the hidden path left out", many.Results, protocol.Deref(many.Error), want)
	}

	if stale := fsAskWrite(app, "", "notes/todo.txt", "oat milk", "deadbeef"); !stale.Success || stale.Result == nil || !stale.Result.Conflict || protocol.Deref(stale.Result.CurrentHash) != hash {
		t.Fatalf("a write against a stale hash = %+v, want a conflict naming the current hash %s", stale.Result, hash)
	}
	saved := fsAskWrite(app, "", "notes/todo.txt", "oat milk", hash)
	if !saved.Success || saved.Result == nil || saved.Result.Conflict || saved.Result.Hash == nil {
		t.Fatalf("a write against the current hash = %+v, want it saved", saved.Result)
	}
	if read := fsAskRead(app, "", "notes/todo.txt"); read.Result == nil || read.Result.Content != "oat milk" || read.Result.Hash != *saved.Result.Hash {
		t.Fatalf("reading after the edit = %+v, want the new content at the edit's hash", read.Result)
	}
}

func TestFsChangedTellsTheAppsWhoChangedAFileUnderWhichRoot(t *testing.T) {
	w := newFsWorld(t)
	app := pickerApp(w)
	watcher := w.App()
	root := fsNotebookRoot(t, w)

	fsAskWrite(app, "", "/notes/todo.md", "x", "")
	if ui := fsAwaitChanged(watcher, func(m protocol.FsChangedMessage) bool { return m.Origin == "ui" }); ui.Root != root || !slices.Equal(ui.Paths, []string{"notes/todo.md"}) {
		t.Fatalf("the app's write reached the other app as %+v, want origin ui under %s with the normalized path", ui, root)
	}

	fsAskWrite(app, "", "own.md", "attn wrote this", "")
	fsWriteFile(t, filepath.Join(root, "ext.md"), []byte("edited externally"))
	external := fsAwaitChanged(watcher, func(m protocol.FsChangedMessage) bool {
		return m.Origin == "external" && (slices.Contains(m.Paths, "ext.md") || slices.Contains(m.Paths, "own.md"))
	})
	if !slices.Contains(external.Paths, "ext.md") || slices.Contains(external.Paths, "own.md") || external.Root != root {
		t.Fatalf("the edit made outside attn arrived as %+v, want ext.md under %s without attn's own write", external, root)
	}

	elsewhere := fsDir(t, "elsewhere")
	if watched := fsAskWatch(app, elsewhere); !watched.Success {
		t.Fatalf("watching %s: %s", elsewhere, protocol.Deref(watched.Error))
	}
	fsAskWrite(app, elsewhere, "a.md", "x", "")
	if moved := fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool { return m.Root == elsewhere && slices.Contains(m.Paths, "a.md") }); moved.Origin != "ui" {
		t.Fatalf("the write outside the notebook arrived as %+v, want origin ui", moved)
	}
}

func TestTheDataFolderIsClosedInAnyLetterCaseItsDiskAccepts(t *testing.T) {
	w, beside := newFsWorldWithAFolderBesideIt(t)
	shouted := filepath.Join(filepath.Dir(w.Dir), strings.ToUpper(filepath.Base(w.Dir)))
	if _, err := os.Stat(shouted); err != nil {
		t.Skip("this disk tells letter case apart")
	}
	app := pickerApp(w)
	fsWriteFile(t, filepath.Join(w.Dir, "asks", "kept.md"), []byte("kept"))
	fsLink(t, beside, filepath.Join(w.Dir, "leads-out"))

	refused := func(what string, success bool, refusal *string, sentence string) {
		t.Helper()
		if said := protocol.Deref(refusal); success || !strings.Contains(said, sentence) {
			t.Errorf("%s = success %v, error %q; want a refusal that says %q", what, success, said, sentence)
		}
	}
	const closed = "must be outside the attn data dir"
	for _, folder := range []string{shouted, filepath.Join(shouted, "asks"), filepath.Join(shouted, "not-there-yet"), filepath.Join(shouted, "leads-out")} {
		listed := fsAskList(app, folder, "")
		refused("listing "+folder, listed.Success, listed.Error, closed)
		written := fsAskWrite(app, folder, "planted.md", "planted", "")
		refused("writing in "+folder, written.Success, written.Error, closed)
		saved := testworld.Request(app, protocol.TileDocumentWriteMessage{
			Cmd: protocol.CmdTileDocumentWrite, ProfileID: protocol.ProfileID(app.SelectedProfile()), Path: filepath.Join(folder, "saved.md"), Content: "saved", RequestID: protocol.Ptr(folder),
		}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool { return protocol.Deref(r.RequestID) == folder })
		refused("saving a document in "+folder, saved.Success, saved.Error, closed)
	}
	opened := testworld.OpenFile(app, testworld.PathOn("", filepath.Join(shouted, "asks", "kept.md")))
	refused("opening a file by path", opened.Success, opened.Error, "is in attn's own data folder")
	for _, folder := range []string{w.Dir, filepath.Join(w.Dir, "asks"), filepath.Join(w.Dir, "not-there-yet"), beside} {
		for _, name := range []string{"planted.md", "saved.md"} {
			if _, err := os.Stat(filepath.Join(folder, name)); err == nil {
				t.Errorf("a refused write left %s in %s", name, folder)
			}
		}
	}
}

func TestExplicitFsRootsAreOnlyForTheAuthenticatedAppAndNeverTheDataDir(t *testing.T) {
	w := newFsWorld(t)
	app := pickerApp(w)
	notebookRoot := fsNotebookRoot(t, w)
	external := fsDir(t, "external")
	fsWriteFile(t, filepath.Join(external, "secret.txt"), []byte("top secret"))

	if watched := fsAskWatch(app, external); !watched.Success || protocol.Deref(watched.Root) != external {
		t.Fatalf("watching %s = %+v", external, watched)
	}
	written := fsAskWrite(app, external, "notes/todo.txt", "buy milk", "")
	if !written.Success || written.Result == nil || written.Result.Path != "notes/todo.txt" {
		t.Fatalf("writing under %s = %+v (%s)", external, written.Result, protocol.Deref(written.Error))
	}
	if _, err := os.Stat(filepath.Join(external, "notes", "todo.txt")); err != nil {
		t.Fatalf("the write did not land under the explicit root: %v", err)
	}
	if _, err := os.Stat(filepath.Join(notebookRoot, "notes", "todo.txt")); err == nil {
		t.Fatal("the write landed under the notebook root")
	}
	if listed := fsAskList(app, external, "notes"); !listed.Success || len(listed.Entries) != 1 || listed.Entries[0].Path != "notes/todo.txt" {
		t.Fatalf("listing under the explicit root = %+v", listed.Entries)
	}
	if read := fsAskRead(app, external, "notes/todo.txt"); !read.Success || read.Result == nil || read.Result.Content != "buy milk" {
		t.Fatalf("reading under the explicit root = %+v", read.Result)
	}
	if changed := fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool { return m.Origin == "ui" }); changed.Root != external || !slices.Contains(changed.Paths, "notes/todo.txt") {
		t.Fatalf("the write was announced as %+v, want the explicit root and its relative path", changed)
	}

	links, target := fsDir(t, "links"), fsDir(t, "target")
	if err := os.MkdirAll(filepath.Join(w.Dir, "workers"), 0o755); err != nil {
		t.Fatal(err)
	}
	intoDataDir, intoWorkers, legitimate := filepath.Join(links, "data"), filepath.Join(links, "workers"), filepath.Join(links, "target")
	for link, to := range map[string]string{intoDataDir: w.Dir, intoWorkers: filepath.Join(w.Dir, "workers"), legitimate: target} {
		if err := os.Symlink(to, link); err != nil {
			t.Fatal(err)
		}
	}
	for _, c := range []struct {
		name string
		root string
		want string
	}{
		{"a relative root", "relative/path", ""},
		{"a root inside the data dir", filepath.Join(w.Dir, "notebook"), ""},
		{"a symlink to the data dir", intoDataDir, "outside the attn data dir"},
		{"a symlink into the data dir", intoWorkers, "outside the attn data dir"},
	} {
		if listed := fsAskList(app, c.root, ""); listed.Success || !strings.Contains(protocol.Deref(listed.Error), c.want) {
			t.Errorf("listing %s = %+v (%s), want a refusal mentioning %q", c.name, listed.Entries, protocol.Deref(listed.Error), c.want)
		}
	}
	if planted := fsAskWrite(app, intoDataDir, "planted.md", "x", ""); planted.Success || !strings.Contains(protocol.Deref(planted.Error), "outside the attn data dir") {
		t.Fatalf("writing through a symlink to the data dir = %+v (%s)", planted.Result, protocol.Deref(planted.Error))
	}
	if _, err := os.Stat(filepath.Join(w.Dir, "planted.md")); !os.IsNotExist(err) {
		t.Fatalf("the refused write touched the data dir: %v", err)
	}
	if saved := fsAskWrite(app, legitimate, "note.md", "hello", ""); !saved.Success || saved.Result == nil || saved.Result.Conflict {
		t.Fatalf("writing through a symlink outside the data dir = %+v (%s)", saved.Result, protocol.Deref(saved.Error))
	}
	if _, err := os.Stat(filepath.Join(target, "note.md")); err != nil {
		t.Fatalf("the write through the symlink did not land at its target: %v", err)
	}

	remote := fsRemotePeer(w)
	if read := fsAskRead(remote, external, "secret.txt"); read.Success || !strings.Contains(protocol.Deref(read.Error), "authenticated") {
		t.Errorf("an unauthenticated client read through an explicit root: %+v (%s)", read.Result, protocol.Deref(read.Error))
	}
	if wrote := fsAskWrite(remote, external, "pwned.txt", "attacker-controlled content", ""); wrote.Success || !strings.Contains(protocol.Deref(wrote.Error), "authenticated") {
		t.Errorf("an unauthenticated client wrote through an explicit root: %+v (%s)", wrote.Result, protocol.Deref(wrote.Error))
	}
	if _, err := os.Stat(filepath.Join(external, "pwned.txt")); !os.IsNotExist(err) {
		t.Errorf("the refused write created the file: %v", err)
	}
	if wrote := fsAskWrite(remote, "", "notes/remote.txt", "buy milk", ""); !wrote.Success {
		t.Errorf("an unauthenticated client lost the notebook root: %s", protocol.Deref(wrote.Error))
	}
	if _, err := os.Stat(filepath.Join(notebookRoot, "notes", "remote.txt")); err != nil {
		t.Errorf("the omitted-root write did not land in the notebook: %v", err)
	}

	impostor := w.Connect(protocol.ClientHelloMessage{
		Cmd:              protocol.CmdClientHello,
		ClientKind:       "not-the-native-app",
		Version:          "protocol-" + protocol.ProtocolVersion,
		Capabilities:     []string{},
		ClientToken:      protocol.Ptr(config.ClientToken()),
		BrowserHostToken: protocol.Ptr(config.BrowserHostToken()),
	}, nil)
	testworld.Await[protocol.InitialStateMessage](impostor, protocol.EventInitialState, nil)
	if listed := fsAskList(impostor, external, ""); listed.Success || !strings.Contains(protocol.Deref(listed.Error), "authenticated") {
		t.Errorf("a client that is not the native app listed an explicit root: %+v (%s)", listed.Entries, protocol.Deref(listed.Error))
	}
}
