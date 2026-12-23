package daemon_test

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const overOneMessage = 7 << 20

func pictureBytes(size int) []byte {
	content := make([]byte, size)
	for i := range content {
		content[i] = byte(i >> 3)
	}
	return content
}

func writeFileAt(t *testing.T, path string, content []byte) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, content, 0o644); err != nil {
		t.Fatal(err)
	}
}

func openedFile(t *testing.T, app *testworld.Peer, address protocol.FileAddress) protocol.OpenedFile {
	t.Helper()
	opened := testworld.OpenFile(app, address)
	if !opened.Success {
		t.Fatalf("open %+v: %s", address, protocol.Deref(opened.Error))
	}
	return *opened.File
}

func ticketStatus(w *world, ticket string, header map[string]string) int {
	answer := w.RequestTicket(ticket, header)
	defer answer.Body.Close()
	return answer.StatusCode
}

func TestAPathThatStartsAtTheHomeFolderOpensThere(t *testing.T) {
	home := t.TempDir()
	w := &world{World: prepareWorld(t)}
	w.Vars = append(w.Vars, "HOME="+home)
	w.start()
	app := w.TrustedApp()
	writeFileAt(t, filepath.Join(home, "notes", "plan.txt"), []byte("plan"))

	opened := openedFile(t, app, testworld.PathOn("", "~/notes/plan.txt"))
	if want := filepath.Join(home, "notes", "plan.txt"); protocol.Deref(opened.PathHere) != want || opened.Place == nil || opened.Place.Path != want {
		t.Errorf("~/notes/plan.txt opened as %+v, want it at %s", opened, want)
	}
}

func TestAFileInAModuleFolderOpensByItsPathOnlyInTheModulesProfile(t *testing.T) {
	w := newWorld(t)
	app, cli := w.TrustedApp(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	folder := newModuleFolder(t, cli, "notes")
	manifest := filepath.Join(folder, "module.toml")
	kept := filepath.Join(filepath.Dir(folder), ".files", "notes", "session.json")
	writeFileAt(t, kept, []byte("{}"))
	linked := filepath.Join(folder, "linked.json")
	if err := os.Symlink(kept, linked); err != nil {
		t.Fatal(err)
	}

	opened := openedFile(t, app, testworld.PathOn("", manifest))
	if opened.Place == nil || opened.Place.Path != manifest || protocol.Deref(opened.PathHere) != manifest {
		t.Errorf("the module's manifest opened as %+v, want it at %s, where a person edits it", opened, manifest)
	}
	for _, path := range []string{kept, linked} {
		if opened := testworld.OpenFile(app, testworld.PathOn("", path)); opened.Success || protocol.Deref(opened.Error) == "" {
			t.Errorf("%s, which the module's programs keep, opened as %+v, want it refused with a reason", path, opened)
		}
	}
	outside := w.TrustedApp(createProfile(app, "Other").ID)
	if opened := testworld.OpenFile(outside, testworld.PathOn("", manifest)); opened.Success || !strings.Contains(protocol.Deref(opened.Error), "data folder") {
		t.Errorf("another profile opening it answered success=%v %q, want it refused", opened.Success, protocol.Deref(opened.Error))
	}
}

func TestAFileLargerThanOneMessageOpensByItsAddressAndStreamsAnyRange(t *testing.T) {
	w := newWorld(t)
	app := w.TrustedApp()
	picture, content := filepath.Join(t.TempDir(), "chart.png"), pictureBytes(overOneMessage)
	writeFileAt(t, picture, content)

	opened := openedFile(t, app, testworld.PathOn("", picture))
	if opened.Name != "chart.png" || opened.MediaType != "image/png" || opened.Bytes != len(content) || protocol.Deref(opened.PathHere) != picture {
		t.Fatalf("opened %+v, want chart.png, image/png, %d bytes at %s", opened, len(content), picture)
	}
	if got := w.ReadFile(app, testworld.PathOn("", picture)); !bytes.Equal(got, content) {
		t.Fatal("the ticket streamed other bytes than the file's")
	}
	answer := w.RequestTicket(opened.Ticket, map[string]string{"Range": "bytes=7000000-7000099"})
	defer answer.Body.Close()
	part, err := io.ReadAll(answer.Body)
	if err != nil || answer.StatusCode != http.StatusPartialContent || !bytes.Equal(part, content[7000000:7000100]) {
		t.Fatalf("a range answered %s with %d bytes (%v), want bytes 7000000 to 7000099", answer.Status, len(part), err)
	}
	if got, want := answer.Header.Get("Content-Range"), "bytes 7000000-7000099/7340032"; got != want {
		t.Fatalf("Content-Range is %q, want %q", got, want)
	}
	if status := ticketStatus(w, opened.Ticket, map[string]string{"Range": "bytes=7340032-"}); status != http.StatusRequestedRangeNotSatisfiable {
		t.Fatalf("a range past the end answered %d, want %d", status, http.StatusRequestedRangeNotSatisfiable)
	}
}

func TestATicketsAnswerRunsNothingInABrowser(t *testing.T) {
	w := newWorld(t)
	app, shop := w.TrustedApp(), t.TempDir()
	for name, want := range map[string]string{"page.html": "application/octet-stream", "drawing.svg": "application/octet-stream", "photo.png": "image/png"} {
		writeFileAt(t, filepath.Join(shop, name), []byte("<script>1</script>"))
		answer := w.RequestTicket(openedFile(t, app, testworld.PathOn("", filepath.Join(shop, name))).Ticket, nil)
		_ = answer.Body.Close()
		for header, value := range map[string]string{
			"Content-Type":                 want,
			"X-Content-Type-Options":       "nosniff",
			"Content-Security-Policy":      "default-src 'none'; sandbox",
			"Cross-Origin-Resource-Policy": "same-origin",
		} {
			if got := answer.Header.Get(header); got != value {
				t.Errorf("%s is served with %s %q, want %q", name, header, got, value)
			}
		}
		if got := answer.Header.Get("Cache-Control"); !strings.Contains(got, "no-store") {
			t.Errorf("%s is served with Cache-Control %q, want no-store", name, got)
		}
	}
}

func TestOnlyTheNativeAppOpensAFileAndNoArtifactPageReadsItsTicket(t *testing.T) {
	w := newWorld(t)
	path := filepath.Join(t.TempDir(), "secret.png")
	writeFileAt(t, path, []byte("secret"))
	artifactPage := "http://art-7k3f9m.localhost:" + w.WSAddr[strings.LastIndex(w.WSAddr, ":")+1:]

	hello := helloWithToken(protocol.Ptr(config.ClientToken()))
	hello.ClientKind = protocol.ClientKindNativeApp
	withoutToken := w.Connect(hello, nil)
	hello.BrowserHostToken = protocol.Ptr(config.BrowserHostToken())
	fromAPage := w.Connect(hello, http.Header{"Origin": {"http://localhost:5173"}})
	for name, client := range map[string]*testworld.Peer{"a client without the host token": withoutToken, "a web page": fromAPage} {
		testworld.Await[protocol.InitialStateMessage](client, protocol.EventInitialState, nil)
		if opened := testworld.OpenFile(client, testworld.PathOn("", path)); opened.Success {
			t.Errorf("%s got a ticket", name)
		}
	}

	ticket := openedFile(t, w.TrustedApp(), testworld.PathOn("", path)).Ticket
	for name, header := range map[string]map[string]string{
		"a fetch from an artifact page":    {"Origin": artifactPage},
		"a picture on an artifact page":    {"Sec-Fetch-Site": "cross-site"},
		"a page on another localhost name": {"Sec-Fetch-Site": "same-site"},
		"a page of an opaque origin":       {"Origin": "null"},
	} {
		if status := ticketStatus(w, ticket, header); status != http.StatusForbidden {
			t.Errorf("%s was answered %d, want %d", name, status, http.StatusForbidden)
		}
	}
	if status := ticketStatus(w, ticket, nil); status != http.StatusOK {
		t.Errorf("the app itself was answered %d, want %d", status, http.StatusOK)
	}
}

func TestATicketEndsWithTheAppsConnectionAndWhenItChangesProfile(t *testing.T) {
	w := newWorld(t)
	path := filepath.Join(t.TempDir(), "recording.webm")
	writeFileAt(t, path, nil)
	if err := os.Truncate(path, 64<<20); err != nil {
		t.Fatal(err)
	}
	staying, leaving, switching := w.TrustedApp(), w.TrustedApp(), w.TrustedApp()
	other := createProfile(staying, "Other")
	address := testworld.PathOn("", path)
	kept, left, switched := openedFile(t, staying, address).Ticket, openedFile(t, leaving, address).Ticket, openedFile(t, switching, address).Ticket

	streaming := w.RequestTicket(left, nil)
	defer streaming.Body.Close()
	leaving.Close()
	if _, err := io.Copy(io.Discard, streaming.Body); !errors.Is(err, io.ErrUnexpectedEOF) {
		t.Fatalf("the stream of an app that disconnected ended with %v, want it cut short", err)
	}
	mustProfileRequest(switching, protocol.ProfileSelectMessage{Cmd: protocol.CmdProfileSelect, RequestID: "switch", ProfileID: other.ID}, "switch")
	for name, want := range map[string]struct {
		ticket string
		status int
	}{
		"an app still connected":            {kept, http.StatusOK},
		"an app that disconnected":          {left, http.StatusNotFound},
		"an app that changed profile":       {switched, http.StatusNotFound},
		"nobody, a ticket that was made up": {"MADEUP", http.StatusNotFound},
	} {
		if status := ticketStatus(w, want.ticket, nil); status != want.status {
			t.Errorf("the ticket of %s answers %d, want %d", name, status, want.status)
		}
	}
}

func TestASymbolicLinkOpensTheFileItLeadsToUnlessThatIsInAttnsDataFolder(t *testing.T) {
	w := newWorld(t)
	app, shop := w.TrustedApp(), t.TempDir()
	kept := filepath.Join(config.DataDir(), "asks", "a-1", "shot.png")
	writeFileAt(t, kept, []byte("kept"))
	writeFileAt(t, filepath.Join(shop, "real.png"), []byte("real"))
	for link, target := range map[string]string{"folder": config.DataDir(), "kept.png": kept, "link.png": filepath.Join(shop, "real.png")} {
		if err := os.Symlink(target, filepath.Join(shop, link)); err != nil {
			t.Fatal(err)
		}
	}
	linked := testworld.PathOn("", filepath.Join(shop, "link.png"))
	if opened := openedFile(t, app, linked); opened.Name != "link.png" || opened.MediaType != "image/png" {
		t.Errorf("the link opened as %s, %s, want link.png, image/png", opened.Name, opened.MediaType)
	}
	if got := w.ReadFile(app, linked); string(got) != "real" {
		t.Errorf("the link streamed %q, want the bytes of the file it leads to", got)
	}
	for path, reason := range map[string]string{
		kept: "data folder",
		filepath.Join(shop, "folder", "asks", "a-1", "shot.png"): "data folder",
		shop + "/folder/asks/../asks/a-1/shot.png":               "data folder",
		filepath.Join(shop, "kept.png"):                          "data folder",
		shop:                                                     shop + " on " + machineHere(t) + " is not a regular file",
		filepath.Join(shop, "gone.png"):                          "there is no file at " + filepath.Join(shop, "gone.png") + " on " + machineHere(t),
		filepath.Join(shop, "real.png", "inside.png"):            "there is no file at ",
		"shop/real.png":                                          "absolute",
	} {
		opened := testworld.OpenFile(app, testworld.PathOn("", path))
		if opened.Success || !strings.Contains(protocol.Deref(opened.Error), reason) {
			t.Errorf("opening %s answered success=%v %q, want a refusal that says %q", path, opened.Success, protocol.Deref(opened.Error), reason)
		}
	}
}

func TestAnAsksPictureOpensOnlyInItsOwnProfile(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.TrustedApp()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(asker)
	shot := []byte("the shot")
	path := w.Path("shop", "shot.png")
	writeFileAt(t, path, shot)
	asked, err := w.Client().AskOpen(protocol.SessionID(asker), "", "The banner:\n\n![before](shot.png)"+askQuestion, "", w.Path("shop"),
		protocol.AskImage{Path: path, DataBase64: base64.StdEncoding.EncodeToString(shot)})
	if err != nil {
		t.Fatal(err)
	}
	if got := w.ReadFile(app, testworld.PictureOf(asked.ID, path)); !bytes.Equal(got, shot) {
		t.Fatalf("the ask's picture holds %q, want %q", got, shot)
	}
	outside := w.TrustedApp(createProfile(app, "Other").ID)
	if opened := testworld.OpenFile(outside, testworld.PictureOf(asked.ID, path)); opened.Success || !strings.Contains(protocol.Deref(opened.Error), "gone") {
		t.Fatalf("another profile opening the ask's picture answered success=%v %q, want the ask gone", opened.Success, protocol.Deref(opened.Error))
	}
}

func machineHere(t *testing.T) string {
	t.Helper()
	name, err := os.Hostname()
	if err != nil {
		t.Fatal(err)
	}
	short, _, _ := strings.Cut(name, ".")
	return short
}

func refusesToOpen(t *testing.T, app *testworld.Peer, address protocol.FileAddress, reason string) {
	t.Helper()
	opened := testworld.OpenFile(app, address)
	if opened.Success || !strings.Contains(protocol.Deref(opened.Error), reason) {
		named, _ := json.Marshal(address)
		t.Errorf("opening %s answered success=%v %q, want a refusal that says %q", named, opened.Success, protocol.Deref(opened.Error), reason)
	}
}

func TestAnAttachmentOpensOnlyInItsOwnProfileOnceItIsWhole(t *testing.T) {
	w := newWorld(t)
	app := w.TrustedApp()
	other := w.TrustedApp(createProfile(app, "Other").ID)
	capture, id, picture := uuid.NewString(), uuid.NewString(), quickCapturePNG(t)
	uploadQuickCapture(t, app, capture, id, picture, false)
	refusesToOpen(t, app, testworld.AttachmentOf(id), "not finalized")
	uploadQuickCapture(t, app, capture, id, picture, true)

	opened := openedFile(t, app, testworld.AttachmentOf(id))
	if opened.Name != "screenshot.png" || opened.MediaType != "image/png" {
		t.Fatalf("the attachment opened as %s, %s, want screenshot.png, image/png", opened.Name, opened.MediaType)
	}
	if got := w.ReadFile(app, testworld.AttachmentOf(id)); !bytes.Equal(got, picture) {
		t.Fatalf("the attachment holds %d bytes, want the %d uploaded", len(got), len(picture))
	}
	refusesToOpen(t, other, testworld.AttachmentOf(id), "not finalized")
}

func TestAPicturePastedIntoATerminalOpensInItsOwnProfileUntilTheTerminalCloses(t *testing.T) {
	fake := acpChatFake(fakeagent.Codex)
	w := newWorld(t, fake.harness)
	app := w.TrustedApp()
	other := w.TrustedApp(createProfile(app, "Other").ID)
	shell := w.Spawn(app, shellHarness, w.Path("shell"))
	chat := fake.idle(t, w, app)
	picture := quickCapturePNG(t)

	id, err := pastePictureInto(app, protocol.AttachmentOwnerKindTerminal, shell, picture)
	if err != nil {
		t.Fatalf("paste into the terminal: %v", err)
	}
	if got := w.ReadFile(app, testworld.AttachmentOf(id)); !bytes.Equal(got, picture) {
		t.Fatalf("the pasted picture holds %d bytes, want the %d pasted", len(got), len(picture))
	}
	refusesToOpen(t, other, testworld.AttachmentOf(id), "not finalized")
	for name, refused := range map[string]struct {
		app     *testworld.Peer
		session string
	}{
		"another profile's terminal":    {other, shell},
		"a chat":                        {app, chat},
		"a session that does not exist": {app, uuid.NewString()},
	} {
		if _, err := pastePictureInto(refused.app, protocol.AttachmentOwnerKindTerminal, refused.session, picture); err == nil || !strings.Contains(err.Error(), "no terminal") {
			t.Errorf("a picture for %s answered %v, want a refusal", name, err)
		}
	}

	closeSession(t, w.Client(), shell, "done")
	awaitClosed(app, shell)
	refusesToOpen(t, app, testworld.AttachmentOf(id), "not finalized")
}

func TestANotebookFileOpensFromItsOwnProfilesNotebookOrTheFolderTheAppNames(t *testing.T) {
	w := newWorld(t)
	app := w.TrustedApp()
	other := w.TrustedApp(createProfile(app, "Other").ID)
	theirs := filepath.Join(w.Dir, "other-notebook")
	if saved := notebookSetting(other, "notebook.root", theirs); !protocol.Deref(saved.Success) {
		t.Fatalf("setting Other's Notebook folder: %s", protocol.Deref(saved.Error))
	}
	notebookEffectiveRoot(other, theirs)
	ours, elsewhere := fsNotebookRoot(t, w), fsDir(t, "elsewhere")
	picture := pictureBytes(overOneMessage)
	writeFileAt(t, filepath.Join(ours, "assets", "ours.png"), picture)
	writeFileAt(t, filepath.Join(ours, "assets", "both.png"), []byte("ours"))
	writeFileAt(t, filepath.Join(theirs, "assets", "both.png"), []byte("theirs"))
	writeFileAt(t, filepath.Join(ours, ".attn", "hidden.png"), []byte("hidden"))
	writeFileAt(t, filepath.Join(elsewhere, "note.png"), []byte("beside a note"))
	if err := os.Symlink(filepath.Join(elsewhere, "note.png"), filepath.Join(ours, "assets", "link.png")); err != nil {
		t.Fatal(err)
	}

	if got := w.ReadFile(app, testworld.NotebookFile("", "assets/ours.png")); !bytes.Equal(got, picture) {
		t.Fatalf("the Notebook picture holds %d bytes, want %d", len(got), len(picture))
	}
	for _, own := range []struct {
		app  *testworld.Peer
		want string
	}{{app, "ours"}, {other, "theirs"}} {
		if got := w.ReadFile(own.app, testworld.NotebookFile("", "assets/both.png")); string(got) != own.want {
			t.Errorf("the profile's assets/both.png holds %q, want %q", got, own.want)
		}
	}
	if got := w.ReadFile(app, testworld.NotebookFile(elsewhere, "note.png")); string(got) != "beside a note" {
		t.Fatalf("a file under a folder the app names holds %q, want %q", got, "beside a note")
	}
	refusesToOpen(t, other, testworld.NotebookFile("", "assets/ours.png"), "there is no file at "+filepath.Join(theirs, "assets", "ours.png")+" on "+machineHere(t))
	refusesToOpen(t, app, testworld.NotebookFile("", "../other-notebook/assets/both.png"), "there is no file at ")
	refusesToOpen(t, app, testworld.NotebookFile("", "assets/link.png"), "root")
	refusesToOpen(t, app, testworld.NotebookFile("", ".attn/hidden.png"), "dotfile")
	refusesToOpen(t, app, testworld.NotebookFile(config.DataDir(), "home.db"), "data dir")
}

func TestATicketNeverStreamsAnotherVersionOfItsFile(t *testing.T) {
	w := newWorld(t)
	app := w.TrustedApp()
	path := filepath.Join(t.TempDir(), "recording.webm")
	writeFileAt(t, path, nil)
	if err := os.Truncate(path, 64<<20); err != nil {
		t.Fatal(err)
	}
	first := openedFile(t, app, testworld.PathOn("", path))
	streaming := w.RequestTicket(first.Ticket, nil)
	defer streaming.Body.Close()
	if _, err := io.ReadFull(streaming.Body, make([]byte, 64<<10)); err != nil {
		t.Fatal(err)
	}
	if err := os.Truncate(path, 65<<20); err != nil {
		t.Fatal(err)
	}
	if _, err := io.Copy(io.Discard, streaming.Body); !errors.Is(err, io.ErrUnexpectedEOF) {
		t.Fatalf("a stream whose file changed under it ended with %v, want it cut short", err)
	}
	if status := ticketStatus(w, first.Ticket, nil); status != http.StatusConflict {
		t.Fatalf("the ticket of a changed file answers %d, want %d", status, http.StatusConflict)
	}
	again := openedFile(t, app, testworld.PathOn("", path))
	if again.Version == first.Version || ticketStatus(w, again.Ticket, nil) != http.StatusOK {
		t.Fatalf("opened again, the file is version %s with a ticket that does not answer, want a new version after %s", again.Version, first.Version)
	}
}

func TestAnOutpostMayNotOpenTheFileChannelOnItsHome(t *testing.T) {
	w := newWorld(t)
	path := filepath.Join(t.TempDir(), "home.png")
	writeFileAt(t, path, []byte("home"))
	bridged := make(chan *bridge.Conn, 1)
	startFarOutpost(t, w, func(conn *bridge.Conn) { bridged <- conn })
	app := w.TrustedApp()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
	})
	outpost := <-bridged
	_, _, err := outpost.Open(t.Context(), "file", []byte(`{"read":{"path":"`+path+`","length":4}}`))
	var rejected *bridge.CallRejected
	if !errors.As(err, &rejected) || rejected.Code != bridge.UnknownChannelType {
		t.Fatalf("an outpost opening the file channel on its home got %v, want no such channel", err)
	}
}
