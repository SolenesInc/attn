package daemon_test

import (
	"bytes"
	"database/sql"
	"encoding/base64"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func pasteIntoModule(app *testworld.Peer, module string, png []byte) (string, error) {
	id := uuid.NewString()
	_, err := app.Attachment(protocol.AttachmentPutMessage{
		Cmd: protocol.CmdAttachmentPut, Owner: protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindModule, ID: module},
		AttachmentID: id, Name: "pasted/" + id + ".png", DataBase64: base64.StdEncoding.EncodeToString(png), Final: true,
	})
	return id, err
}

func TestAPicturePastedIntoAModuleLandsInItsFilesFolderForADayAndGoesWithTheModule(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	newFeedModule(t, w, cli)
	awaitModuleSource(app, 0, "feed", 1)
	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	awaitAdapterPID(app, mark)
	files := programFiles(t, cli)
	trusted := w.TrustedApp()
	png, err := base64.StdEncoding.DecodeString(redPNG)
	if err != nil {
		t.Fatal(err)
	}
	paste := func() string {
		t.Helper()
		id, err := pasteIntoModule(trusted, "feed", png)
		if err != nil {
			t.Fatalf("pasting into feed: %v", err)
		}
		return id
	}
	opens := func(address protocol.FileAddress) bool {
		t.Helper()
		return testworld.OpenFile(trusted, address).Success
	}
	pasted := func(id string) protocol.FileAddress { return testworld.ModuleFile("feed", "pasted/"+id+".png") }

	first := paste()
	if got := w.ReadFile(trusted, pasted(first)); !bytes.Equal(got, png) {
		t.Fatalf("the pasted picture opens from the module as %d bytes, want the %d pasted", len(got), len(png))
	}
	if landed, err := os.ReadFile(filepath.Join(files, "pasted", first+".png")); err != nil || string(landed) != string(png) {
		t.Fatalf("the program's files folder holds %d bytes at pasted/%s.png (%v), want the pasted PNG", len(landed), first, err)
	}
	if _, err := pasteIntoModule(trusted, "nope", png); err == nil || !strings.Contains(err.Error(), "nope") {
		t.Fatalf("a paste into a module the profile does not run = %v, want refused naming it", err)
	}

	w.advance(23 * time.Hour)
	second := paste()
	w.advance(2 * time.Hour)
	third := paste()
	if opens(pasted(first)) || opens(testworld.AttachmentOf(first)) {
		t.Fatalf("the paste 25 hours old is still kept after the module's next paste")
	}
	for _, id := range []string{second, third} {
		if !opens(pasted(id)) || !opens(testworld.AttachmentOf(id)) {
			t.Fatalf("paste %s, younger than a day, was removed", id)
		}
	}

	runModule[protocol.ModuleRemoveResult](t, cli, "module remove", command.ModuleRemoveArgs{Module: "feed"})
	for _, id := range []string{second, third} {
		if opens(testworld.AttachmentOf(id)) {
			t.Fatalf("paste %s outlived its module", id)
		}
	}
	if _, err := os.Stat(filepath.Join(files, "pasted")); !os.IsNotExist(err) {
		t.Fatalf("the removed module's pasted folder: %v, want it gone", err)
	}
	w.stop()
	db, err := sql.Open("sqlite3", filepath.Join(w.Dir, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var rows int
	if err := db.QueryRow("SELECT count(*) FROM attachments WHERE owner_kind = 'module'").Scan(&rows); err != nil {
		t.Fatal(err)
	}
	if rows != 0 {
		t.Fatalf("%d rows of pasted pictures outlived their module", rows)
	}
}
