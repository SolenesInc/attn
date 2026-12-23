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
