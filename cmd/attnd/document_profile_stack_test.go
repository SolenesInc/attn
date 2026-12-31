package main_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// documentRequest is a tile_document_read or tile_document_write as it is on the wire, so that a
// test can leave out what the app always sends.
type documentRequest map[string]any

func (r documentRequest) on(host string) documentRequest {
	if host != "" {
		r["host"] = host
	}
	return r
}

func (r documentRequest) readBy(app *testworld.Peer) protocol.TileDocumentReadResultMessage {
	id := uuid.NewString()
	r["cmd"], r["request_id"] = protocol.CmdTileDocumentRead, id
	return testworld.Request(app, r, protocol.EventTileDocumentReadResult, func(a protocol.TileDocumentReadResultMessage) bool { return protocol.Deref(a.RequestID) == id })
}

func (r documentRequest) savedBy(app *testworld.Peer, content, over string) protocol.TileDocumentWriteResultMessage {
	id := uuid.NewString()
	r["cmd"], r["request_id"], r["content"], r["base_hash"] = protocol.CmdTileDocumentWrite, id, content, notebook.Hash([]byte(over))
	return testworld.Request(app, r, protocol.EventTileDocumentWriteResult, func(a protocol.TileDocumentWriteResultMessage) bool { return protocol.Deref(a.RequestID) == id })
}

func TestAMarkdownDocumentIsReadAndSavedOnlyForTheProfileItIsOpenTo(t *testing.T) {
	t.Parallel()
	pair, apps := pairWithSide(t)
	app, side := apps["Default"], apps["Side"]
	shown := app.SelectedProfile()
	third := testworld.Request(pair.Home.App(), protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "third", Name: "Third"}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "third" })
	if !third.Success {
		t.Fatalf("create Third: %+v", third)
	}
	seed := plant(t, pair.Home, "Side notes", "--profile", "Side")
	copied := filepath.Join(reportedCopy(t, pair.Outpost, seed.ID, "--profile", "Side"), unsynced("note.md"))
	mine := plant(t, pair.Home, "Default notes", "--profile", "Default")
	own := filepath.Join(reportedCopy(t, pair.Outpost, mine.ID, "--profile", "Default"), unsynced("note.md"))

	for _, machine := range []struct{ name, host, data, others, own string }{
		{"the home", "", pair.Home.Dir, filepath.Join(pair.Home.Notebook+"-side", unsynced("note.md")), filepath.Join(pair.Home.Notebook, unsynced("note.md"))},
		{"the outpost", pair.Host, pair.Outpost.Dir, copied, own},
	} {
		kept, plain := filepath.Join(machine.data, "kept.md"), filepath.Join(t.TempDir(), "plain.md")
		through := filepath.Join(filepath.Dir(plain), "through.md")
		writeFileAt(t, machine.others, "# held\n")
		if err := os.Symlink(machine.others, through); err != nil {
			t.Fatal(err)
		}
		refused := func(who string, by *testworld.Peer, request func() documentRequest, path, why string) {
			t.Helper()
			writeFileAt(t, path, "# held\n")
			if read := request().readBy(by); read.Success || protocol.Deref(read.Content) != "" || !strings.Contains(protocol.Deref(read.Error), why) || strings.Contains(protocol.Deref(read.Error), "Side") {
				t.Errorf("on %s, %s reading %s answered success=%v %q %q, want it refused: %q", machine.name, who, path, read.Success, protocol.Deref(read.Content), protocol.Deref(read.Error), why)
			}
			if saved := request().savedBy(by, "# taken\n", "# held\n"); saved.Success || protocol.Deref(saved.Error) == "" {
				t.Errorf("on %s, %s saving %s answered success=%v %q, want it refused with a reason", machine.name, who, path, saved.Success, protocol.Deref(saved.Error))
			}
			if kept, err := os.ReadFile(path); err != nil || string(kept) != "# held\n" {
				t.Errorf("on %s, %s left %s holding %q (%v), want it untouched", machine.name, who, path, kept, err)
			}
		}
		for _, path := range []string{plain, kept, machine.others, through} {
			refused("an app that names no profile", app, func() documentRequest { return documentRequest{"path": path}.on(machine.host) }, path, "names none")
		}
		named := func(path, profile string) func() documentRequest {
			return func() documentRequest {
				return documentRequest{"path": path, "profile_id": profile}.on(machine.host)
			}
		}
		refused("the app", app, named(kept, shown), kept, "data folder")
		refused("the app", app, named(machine.others, shown), machine.others, "another profile's Notebook")
		refused("the app", app, named(through, shown), through, "another profile's Notebook")
		refused("the app for a third profile", app, named(machine.others, string(third.Profile.ID)), machine.others, "another profile")
		refused("a client that is not the app", pair.Home.App(), named(plain, shown), plain, "authenticated attn app")
		refused("a client that is not the app and names no profile", pair.Home.App(), func() documentRequest { return documentRequest{"path": plain}.on(machine.host) }, plain, "authenticated attn app")

		writeFileAt(t, machine.others, "# held\n")
		madeInSide := named(machine.others, side.SelectedProfile())
		if read := madeInSide().readBy(app); read.Success || !strings.Contains(protocol.Deref(read.Error), "another profile") {
			t.Errorf("on %s, the app reading Side's file while it shows Default answered success=%v %q, want it refused", machine.name, read.Success, protocol.Deref(read.Error))
		}
		if saved := madeInSide().savedBy(app, "# edited in Side\n", "# held\n"); !saved.Success || protocol.Deref(saved.Conflict) {
			t.Errorf("on %s, the app saving an edit made in Side while it shows Default answered %+v (%s)", machine.name, saved, protocol.Deref(saved.Error))
		}
		requireContent(t, machine.others, "# edited in Side\n")

		for _, path := range []string{plain, machine.own} {
			writeFileAt(t, path, "# held\n")
			if read := named(path, shown)().readBy(app); !read.Success || protocol.Deref(read.Content) != "# held\n" {
				t.Errorf("on %s, the app reading %s answered success=%v %q %q, want the file", machine.name, path, read.Success, protocol.Deref(read.Content), protocol.Deref(read.Error))
			}
			if saved := named(path, shown)().savedBy(app, "# mine\n", "# held\n"); !saved.Success || protocol.Deref(saved.Conflict) {
				t.Errorf("on %s, the app saving %s answered %+v (%s)", machine.name, path, saved, protocol.Deref(saved.Error))
			}
			requireContent(t, path, "# mine\n")
		}
	}
}
