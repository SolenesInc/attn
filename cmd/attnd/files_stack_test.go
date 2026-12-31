package main_test

import (
	"bytes"
	"errors"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const overOneMessage = 7 << 20

func TestAPictureOnAnOutpostOpensForTheAppAtTheHomeAndForTheAppOnThatOutpost(t *testing.T) {
	t.Parallel()
	w := newReverseWorld(t)
	laptop := w.join()
	picture := filepath.Join(t.TempDir(), "chart.png")
	content := writeImage(t, picture, overOneMessage)
	atHome, onLaptop := w.home.TrustedApp(), w.laptop.TrustedApp()
	address := testworld.PathOn(laptop.ID, picture)

	if got := w.home.ReadFile(atHome, address); !bytes.Equal(got, content) {
		t.Fatalf("the app at the home read %d bytes, want the outpost's %d", len(got), len(content))
	}
	if got := w.laptop.ReadFile(onLaptop, address); !bytes.Equal(got, content) {
		t.Fatalf("the app on the outpost read %d bytes, want its machine's %d", len(got), len(content))
	}
	if opened := testworld.OpenFile(atHome, address); opened.File.PathHere != nil {
		t.Errorf("the app at the home was told the outpost's file is on its machine, at %s", *opened.File.PathHere)
	}
	if opened := testworld.OpenFile(onLaptop, address); protocol.Deref(opened.File.PathHere) != picture {
		t.Errorf("the app on the outpost was told its own file is at %q, want %s", protocol.Deref(opened.File.PathHere), picture)
	}
	ranged := w.laptop.RequestTicket(testworld.OpenFile(onLaptop, address).File.Ticket, map[string]string{"Range": "bytes=7000000-7000099"})
	defer ranged.Body.Close()
	if part, err := io.ReadAll(ranged.Body); err != nil || ranged.StatusCode != http.StatusPartialContent || !bytes.Equal(part, content[7000000:7000100]) {
		t.Errorf("a range through the outpost answered %s with %d bytes (%v), want bytes 7000000 to 7000099", ranged.Status, len(part), err)
	}
	ofAnotherOrigin := w.laptop.RequestTicket(testworld.OpenFile(onLaptop, address).File.Ticket, map[string]string{"Origin": "http://art-7k3f9m.localhost"})
	defer ofAnotherOrigin.Body.Close()
	if ofAnotherOrigin.StatusCode != http.StatusForbidden {
		t.Errorf("an artifact page on the outpost was answered %s, want 403", ofAnotherOrigin.Status)
	}
}

func TestAnOutpostRefusesItsOwnDataFolderAndAFileThatChanged(t *testing.T) {
	t.Parallel()
	pair := testworld.PrepareOutpostPair(t, testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t, testworld.WithoutAgentKit()))
	pair.Start()
	app := pair.Home.TrustedApp()

	shop := t.TempDir()
	kept, linkToKept := filepath.Join(pair.Outpost.Dir, "browser-host-token"), filepath.Join(shop, "kept.png")
	writeAskFile(t, kept, "token")
	writeAskFile(t, filepath.Join(shop, "real.png"), "real")
	for link, target := range map[string]string{linkToKept: kept, filepath.Join(shop, "link.png"): filepath.Join(shop, "real.png")} {
		if err := os.Symlink(target, link); err != nil {
			t.Fatal(err)
		}
	}
	for _, path := range []string{kept, linkToKept} {
		if opened := testworld.OpenFile(app, testworld.PathOn(pair.Host, path)); opened.Success || !strings.Contains(protocol.Deref(opened.Error), "data folder") {
			t.Errorf("opening %s, which leads into the outpost's data folder, answered success=%v %q, want a refusal", path, opened.Success, protocol.Deref(opened.Error))
		}
	}
	if got := pair.Home.ReadFile(app, testworld.PathOn(pair.Host, filepath.Join(shop, "link.png"))); string(got) != "real" {
		t.Errorf("a link on the outpost streamed %q, want the bytes of the file it leads to", got)
	}

	recording := filepath.Join(shop, "recording.webm")
	writeAskFile(t, recording, "")
	if err := os.Truncate(recording, 64<<20); err != nil {
		t.Fatal(err)
	}
	opened := testworld.OpenFile(app, testworld.PathOn(pair.Host, recording))
	if !opened.Success {
		t.Fatal(protocol.Deref(opened.Error))
	}
	streaming := pair.Home.RequestTicket(opened.File.Ticket, nil)
	defer streaming.Body.Close()
	if _, err := io.ReadFull(streaming.Body, make([]byte, 64<<10)); err != nil {
		t.Fatal(err)
	}
	if err := os.Truncate(recording, 65<<20); err != nil {
		t.Fatal(err)
	}
	if _, err := io.Copy(io.Discard, streaming.Body); !errors.Is(err, io.ErrUnexpectedEOF) {
		t.Errorf("a stream from the outpost whose file changed ended with %v, want it cut short", err)
	}
	after := pair.Home.RequestTicket(opened.File.Ticket, nil)
	defer after.Body.Close()
	if after.StatusCode != http.StatusConflict {
		t.Errorf("the ticket of the changed file answers %s, want 409", after.Status)
	}
}

func TestAPathInAnOutpostsCopyOfTheNotebookOpensTheHomesOwnFile(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	seed := plant(t, pair.Home, "Outpost report", "-m", "A file an agent on the outpost names by its path")
	copied := filepath.Join(reportedCopy(t, pair.Outpost, seed.ID), "seeds", seed.ID, "report.pdf")
	kept := notebookPath(pair.Home, "seeds", seed.ID, "report.pdf")
	writeFileAt(t, kept, "the home's report")
	writeFileAt(t, copied, "only on the outpost")
	app, named := pair.Home.TrustedApp(), testworld.PathOn(pair.Host, copied)

	requireHomesOwn := func(when string) {
		t.Helper()
		opened := testworld.OpenFile(app, named)
		if !opened.Success {
			t.Fatalf("%s: %s", when, protocol.Deref(opened.Error))
		}
		if opened.File.Place.Host != nil || opened.File.Place.Path != kept || protocol.Deref(opened.File.PathHere) != kept {
			t.Errorf("%s: %s opened as %+v, want the home's own %s", when, copied, opened.File, kept)
		}
		if brought := testworld.BringFile(app, named, nil); protocol.Deref(brought.Path) != kept || len(brought.Progress) != 0 {
			t.Errorf("%s: bringing it answered %q %q after %d progress events, want %s and nothing copied", when, protocol.Deref(brought.Path), protocol.Deref(brought.Error), len(brought.Progress), kept)
		}
	}
	requireHomesOwn("while the outpost runs")
	pair.Outpost.Stop()
	requireHomesOwn("while the outpost is stopped")
	pair.Home.Stop()
	pair.Home.Start()
	app = pair.Home.TrustedApp()
	requireHomesOwn("after the home restarted without the outpost")
}

func TestANotebooksFilesOpenOnlyInTheProfilesThatUseItAtTheHomeAndOnAnOutpost(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	pair.Outpost.Start()
	pair.Home.Start()
	created := testworld.Request(pair.Home.App(), protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "side", Name: "Side"}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "side" })
	if !created.Success {
		t.Fatalf("create Side: %+v", created)
	}
	sideNotebook := pair.Home.Notebook + "-side"
	requireStdout(t, pair.Home.Attn("settings", "set", "notebook.root", sideNotebook, "--profile", "Side"))
	pair.Connect()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)

	apps := map[string]*testworld.Peer{"Default": pair.Home.TrustedApp(), "Side": pair.Home.TrustedApp(string(created.Profile.ID))}
	refused := func(asking string, named protocol.FileAddress) {
		t.Helper()
		if opened := testworld.OpenFile(apps[asking], named); opened.Success || !strings.Contains(protocol.Deref(opened.Error), "another profile's Notebook") {
			t.Errorf("%s opening %s answered success=%v %q, want it refused", asking, named.Path.Path, opened.Success, protocol.Deref(opened.Error))
		}
		for _, to := range []*string{nil, &pair.Host} {
			if brought := testworld.BringFile(apps[asking], named, to); brought.Success || !strings.Contains(protocol.Deref(brought.Error), "another profile's Notebook") {
				t.Errorf("%s bringing %s to %q answered success=%v %q, want it refused", asking, named.Path.Path, protocol.Deref(to), brought.Success, protocol.Deref(brought.Error))
			}
		}
	}
	reads := func(asking string, named protocol.FileAddress, content string) {
		t.Helper()
		if got := pair.Home.ReadFile(apps[asking], named); string(got) != content {
			t.Errorf("%s reads its own %s as %q, want %q", asking, named.Path.Path, got, content)
		}
	}
	for owner, notebook := range map[string]string{"Default": pair.Home.Notebook, "Side": sideNotebook} {
		seed := plant(t, pair.Home, owner+" report", "--profile", owner)
		copied := reportedCopy(t, pair.Outpost, seed.ID, "--profile", owner)
		kept, linked := filepath.Join(notebook, "report.pdf"), filepath.Join(t.TempDir(), "report.pdf")
		writeFileAt(t, kept, owner+" at the home")
		writeFileAt(t, filepath.Join(notebook, unsynced("report.pdf")), owner+" at the home")
		writeFileAt(t, filepath.Join(copied, unsynced("report.pdf")), owner+" on the outpost")
		if err := os.Symlink(kept, linked); err != nil {
			t.Fatal(err)
		}
		mapped := testworld.OpenFile(apps[owner], testworld.PathOn(pair.Host, filepath.Join(copied, "report.pdf")))
		if !mapped.Success || mapped.File.Place.Host != nil || mapped.File.Place.Path != kept {
			t.Errorf("%s's copy opened as %+v (%s), want the home's own %s", owner, mapped.File, protocol.Deref(mapped.Error), kept)
		}
		fromUserHome, err := filepath.Rel(pair.Outpost.UserHome, filepath.Join(copied, unsynced("report.pdf")))
		if err != nil {
			t.Fatal(err)
		}
		for _, place := range []struct {
			named   protocol.FileAddress
			content string
		}{
			{testworld.PathOn("", kept), owner + " at the home"},
			{testworld.PathOn("", linked), owner + " at the home"},
			{testworld.PathOn(pair.Host, filepath.Join(copied, "report.pdf")), owner + " at the home"},
			{testworld.PathOn(pair.Host, "~/"+fromUserHome), owner + " on the outpost"},
		} {
			for asking := range apps {
				if asking == owner {
					reads(asking, place.named, place.content)
				} else {
					refused(asking, place.named)
				}
			}
		}
	}
}

func TestALinkInTheProfilesOwnNotebookOpensWhereItLeadsButNotIntoAnotherNotebookOrAttnsData(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	pair.Outpost.Start()
	pair.Home.Start()
	created := testworld.Request(pair.Home.App(), protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "side", Name: "Side"}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "side" })
	if !created.Success {
		t.Fatalf("create Side: %+v", created)
	}
	sideNotebook := pair.Home.Notebook + "-side"
	requireStdout(t, pair.Home.Attn("settings", "set", "notebook.root", sideNotebook, "--profile", "Side"))
	pair.Connect()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	copyOf := func(owner string) string {
		return reportedCopy(t, pair.Outpost, plant(t, pair.Home, owner+" report", "--profile", owner).ID, "--profile", owner)
	}

	app := pair.Home.TrustedApp()
	for machine, on := range map[string]struct {
		host, own, others string
		stack             *testworld.Stack
	}{
		"the home":    {"", pair.Home.Notebook, sideNotebook, pair.Home},
		"the outpost": {pair.Host, copyOf("Default"), copyOf("Side"), pair.Outpost},
	} {
		for name, leads := range map[string]struct{ to, refused string }{
			"repository.pdf": {filepath.Join(t.TempDir(), "design.pdf"), ""},
			"others.pdf":     {filepath.Join(on.others, unsynced("design.pdf")), "another profile's Notebook"},
			"data.pdf":       {filepath.Join(on.stack.Dir, "design.pdf"), "attn's own data folder"},
		} {
			writeFileAt(t, leads.to, name)
			link := filepath.Join(on.own, unsynced(name))
			if err := os.Symlink(leads.to, link); err != nil {
				t.Fatal(err)
			}
			fromUserHome, err := filepath.Rel(on.stack.UserHome, link)
			if err != nil {
				t.Fatal(err)
			}
			opened := testworld.OpenFile(app, testworld.PathOn(on.host, "~/"+fromUserHome))
			if leads.refused == "" {
				if !opened.Success {
					t.Errorf("on %s, a link to a file in a repository answered %q, want the file", machine, protocol.Deref(opened.Error))
				} else if got := pair.Home.ReadFile(app, testworld.PathOn(on.host, "~/"+fromUserHome)); string(got) != name {
					t.Errorf("on %s, a link to a file in a repository read %q, want %q", machine, got, name)
				}
				continue
			}
			if opened.Success || !strings.Contains(protocol.Deref(opened.Error), leads.refused) {
				t.Errorf("on %s, %s answered success=%v %q, want it refused as in %s", machine, name, opened.Success, protocol.Deref(opened.Error), leads.refused)
			}
		}
	}
}
