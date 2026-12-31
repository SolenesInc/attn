package main_test

import (
	"bytes"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func preparedPair(t *testing.T) *testworld.OutpostPair {
	t.Helper()
	machine := func() *testworld.Stack {
		return testworld.NewStack(t, testworld.WithoutAgentKit(), testworld.WithNotebooksBesideTheDataFolder())
	}
	return testworld.PrepareOutpostPair(t, machine(), machine())
}

func broughtTo(t *testing.T, app *testworld.Peer, address protocol.FileAddress, host *string) string {
	t.Helper()
	brought := testworld.BringFile(app, address, host)
	if !brought.Success {
		t.Fatalf("bring %+v: %s", address, protocol.Deref(brought.Error))
	}
	return *brought.Path
}

func requireGone(t *testing.T, what, path string) {
	t.Helper()
	if _, err := os.Stat(path); !errors.Is(err, os.ErrNotExist) {
		t.Errorf("%s is still at %s (%v)", what, path, err)
	}
}

// filesNamed counts the files called name anywhere in a machine's data folder.
func filesNamed(t *testing.T, s *testworld.Stack, name string) int {
	t.Helper()
	found := 0
	if err := filepath.WalkDir(s.Dir, func(_ string, entry fs.DirEntry, err error) error {
		if errors.Is(err, os.ErrNotExist) {
			return nil
		}
		if err == nil && entry.Name() == name {
			found++
		}
		return err
	}); err != nil {
		t.Fatal(err)
	}
	return found
}

func TestAFileIsBroughtToAnotherMachineReadOnlyUnderItsName(t *testing.T) {
	t.Parallel()
	w := newReverseWorld(t)
	laptop := w.join()
	recording := filepath.Join(t.TempDir(), "recording.webm")
	content := writeImage(t, recording, overOneMessage)
	atHome, onLaptop := w.home.TrustedApp(), w.laptop.TrustedApp()

	for name, to := range map[string]struct {
		app   *testworld.Peer
		from  protocol.FileAddress
		stack *testworld.Stack
	}{
		"from the outpost to the app's home": {atHome, testworld.PathOn(laptop.ID, recording), w.home},
		"from the home to the app's outpost": {onLaptop, testworld.PathOn("", recording), w.laptop},
	} {
		brought := testworld.BringFile(to.app, to.from, nil)
		if !brought.Success {
			t.Fatalf("%s: %s", name, protocol.Deref(brought.Error))
		}
		path := *brought.Path
		if got, err := os.ReadFile(path); err != nil || !bytes.Equal(got, content) {
			t.Fatalf("%s: read %d bytes at %s (%v), want the file's %d", name, len(got), path, err, len(content))
		}
		if !strings.HasPrefix(path, to.stack.Dir+"/") || filepath.Base(path) != "recording.webm" {
			t.Errorf("%s: brought to %s, want recording.webm in that machine's data folder", name, path)
		}
		if stat, err := os.Stat(path); err != nil || stat.Mode().Perm()&0o222 != 0 {
			t.Errorf("%s: the brought file can be written (%v, %v)", name, stat, err)
		}
		if len(brought.Progress) < 2 {
			t.Fatalf("%s: %d progress events", name, len(brought.Progress))
		}
		sent := -1
		for _, progress := range brought.Progress {
			if progress.Bytes <= sent || progress.Total != len(content) {
				t.Fatalf("%s: progress %d of %d after %d", name, progress.Bytes, progress.Total, sent)
			}
			sent = progress.Bytes
		}
		if first := brought.Progress[0].Bytes; first != 0 || sent != len(content) {
			t.Errorf("%s: progress went from %d to %d, want 0 to %d", name, first, sent, len(content))
		}
		if again := testworld.BringFile(to.app, to.from, nil); protocol.Deref(again.Path) != path || len(again.Progress) != 0 {
			t.Errorf("%s: brought again to %q with %d progress events, want %s and none", name, protocol.Deref(again.Path), len(again.Progress), path)
		}
	}

	empty := filepath.Join(t.TempDir(), "empty.log")
	writeAskFile(t, empty, "")
	for _, path := range []string{
		broughtTo(t, atHome, testworld.PathOn(laptop.ID, empty), nil),
		broughtTo(t, onLaptop, testworld.PathOn("", empty), nil),
	} {
		if stat, err := os.Stat(path); err != nil || stat.Size() != 0 {
			t.Errorf("an empty file was brought to %s as %v (%v)", path, stat, err)
		}
	}

	if path := broughtTo(t, atHome, testworld.PathOn(laptop.ID, recording), &laptop.ID); path != recording {
		t.Errorf("a file already on the machine was brought to %s, want it left at %s", path, recording)
	}
}

func TestTextBroughtToTheHomeIsReadInItsFolderAndNeverWritten(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	pair.Start()
	app, log := pair.Home.TrustedApp(), filepath.Join(t.TempDir(), "run.log")
	writeAskFile(t, log, "line 1\n")
	path := broughtTo(t, app, testworld.PathOn(pair.Host, log), nil)
	folder := filepath.Dir(path)
	read := func(root string) protocol.FsReadResultMessage {
		id := uuid.NewString()
		return testworld.Request(app, protocol.FsReadMessage{Cmd: protocol.CmdFsRead, RequestID: &id, Root: &root, Path: "run.log"},
			protocol.EventFsReadResult, func(m protocol.FsReadResultMessage) bool { return m.RequestID == id })
	}

	if got := read(folder); !got.Success || got.Result == nil || got.Result.Content != "line 1\n" {
		t.Errorf("the brought log reads as %+v (%s), want the outpost's text", got.Result, protocol.Deref(got.Error))
	}
	id := uuid.NewString()
	written := testworld.Request(app, protocol.FsWriteMessage{Cmd: protocol.CmdFsWrite, RequestID: &id, Root: &folder, Path: "run.log", Content: "changed"},
		protocol.EventFsWriteResult, func(m protocol.FsWriteResultMessage) bool { return m.RequestID == id })
	if written.Success || !strings.Contains(protocol.Deref(written.Error), "change it there") {
		t.Errorf("writing the brought log answered success=%v %q, want it refused", written.Success, protocol.Deref(written.Error))
	}
	otherProfiles := filepath.Join(filepath.Dir(filepath.Dir(folder)), "another-profile", filepath.Base(folder))
	for _, root := range []string{filepath.Dir(folder), otherProfiles, pair.Home.Dir} {
		if got := read(root); got.Success || !strings.Contains(protocol.Deref(got.Error), "data dir") {
			t.Errorf("reading in %s answered success=%v %q, want the data folder refused", root, got.Success, protocol.Deref(got.Error))
		}
	}
}

func TestAFileBroughtToAnAgentsMachineOpensFromThereInItsOwnProfileOnly(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	pair.Start()
	app, report := pair.Home.TrustedApp(), filepath.Join(t.TempDir(), "report.pdf")
	writeAskFile(t, report, "%PDF-1.7")

	for machine, host := range map[string]string{"the outpost": pair.Host, "the home": ""} {
		from := testworld.PathOn("", report)
		if host == "" {
			from = testworld.PathOn(pair.Host, report)
		}
		path := broughtTo(t, app, from, &host)
		if got := pair.Home.ReadFile(app, testworld.PathOn(host, path)); string(got) != "%PDF-1.7" {
			t.Errorf("the file brought to %s reads as %q", machine, got)
		}
		folder := filepath.Dir(path)
		others := filepath.Join(filepath.Dir(filepath.Dir(folder)), "another-profile", filepath.Base(folder))
		if err := os.MkdirAll(others, 0o700); err != nil {
			t.Fatal(err)
		}
		writeAskFile(t, filepath.Join(others, "report.pdf"), "another profile's")
		opened := testworld.OpenFile(app, testworld.PathOn(host, filepath.Join(others, "report.pdf")))
		if opened.Success || !strings.Contains(protocol.Deref(opened.Error), "data folder") {
			t.Errorf("another profile's file on %s answered success=%v %q, want it refused", machine, opened.Success, protocol.Deref(opened.Error))
		}
	}
}

func TestAFileThatCannotBeBroughtIsRefusedAndLeavesNothing(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	pair.Outpost.StartWritingFilesOfAtMost(64 << 20)
	pair.Home.Start()
	pair.Connect()
	app, shop := pair.Home.TrustedApp(), t.TempDir()
	sized := func(name string, bytes int64) string {
		path := filepath.Join(shop, name)
		writeAskFile(t, path, "")
		if err := os.Truncate(path, bytes); err != nil {
			t.Fatal(err)
		}
		return path
	}
	real, link := sized("real.pdf", 4), filepath.Join(shop, "link.pdf")
	if err := os.Symlink(real, link); err != nil {
		t.Fatal(err)
	}
	for name, refused := range map[string]struct {
		from   protocol.FileAddress
		host   *string
		reason string
	}{
		"a symbolic link on the outpost":      {testworld.PathOn(pair.Host, link), nil, "symbolic link"},
		"a symbolic link already there":       {testworld.PathOn("", link), nil, "symbolic link"},
		"a file larger than the home's cache": {testworld.PathOn(pair.Host, sized("huge.webm", 2<<30+1)), nil, "2 GiB"},
		"a file larger than the outpost's":    {testworld.PathOn("", sized("huge.webm", 2<<30+1)), &pair.Host, "2 GiB"},
		"a file the outpost cannot write":     {testworld.PathOn("", sized("wide.webm", 80<<20)), &pair.Host, "file too large"},
		"a file that is not there":            {testworld.PathOn(pair.Host, filepath.Join(shop, "gone.pdf")), nil, "there is no file at " + filepath.Join(shop, "gone.pdf") + " on "},
	} {
		brought := testworld.BringFile(app, refused.from, refused.host)
		if brought.Success || !strings.Contains(protocol.Deref(brought.Error), refused.reason) {
			t.Errorf("%s: answered success=%v %q, want a refusal that says %q", name, brought.Success, protocol.Deref(brought.Error), refused.reason)
		}
	}
	for _, name := range []string{"link.pdf", "huge.webm", "wide.webm", "gone.pdf"} {
		if left := filesNamed(t, pair.Home, name) + filesNamed(t, pair.Outpost, name); left != 0 {
			t.Errorf("%s was refused and left %d files", name, left)
		}
	}
}

func TestTheNextStartRemovesWhatACrashLeftOfABroughtFile(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	staged := pair.Home.PauseAt(pausepoint.FileStaged)
	pair.Start()
	recording := filepath.Join(t.TempDir(), "recording.webm")
	writeImage(t, recording, overOneMessage)
	testworld.StartBringing(pair.Home.TrustedApp(), testworld.PathOn(pair.Host, recording), nil)
	staged.Await()
	pair.Home.Kill()
	if left := filesNamed(t, pair.Home, "recording.webm"); left != 1 {
		t.Fatalf("the crash left %d files, want the unfinished one", left)
	}
	pair.Home.Start()
	if left := filesNamed(t, pair.Home, "recording.webm"); left != 0 {
		t.Errorf("%d files a crash left are still there after the next start", left)
	}
}

func TestADeletedProfilesFilesLeaveEveryMachineAndNoOthersDo(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	forgotten := pair.Outpost.EveryPassOf(pausepoint.FilesForgotten)
	pair.Start()
	recording := filepath.Join(t.TempDir(), "recording.webm")
	writeImage(t, recording, overOneMessage)
	kept := pair.Home.TrustedApp()
	type side struct {
		profile         protocol.Profile
		home, onOutpost string
	}
	create := func(name string) side {
		created := testworld.Request(kept, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: name, Name: name},
			protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == name })
		app := pair.Home.TrustedApp(string(created.Profile.ID))
		return side{*created.Profile, broughtTo(t, app, testworld.PathOn(pair.Host, recording), nil), broughtTo(t, app, testworld.PathOn("", recording), &pair.Host)}
	}
	remove := func(gone side) {
		id := "delete " + gone.profile.ID
		deleted := testworld.Request(kept, protocol.ProfileDeleteMessage{Cmd: protocol.CmdProfileDelete, RequestID: string(id), ProfileID: gone.profile.ID, ExpectedRevision: gone.profile.Revision},
			protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == string(id) })
		if !deleted.Success {
			t.Fatal(protocol.Deref(deleted.Error))
		}
	}
	reached, unreached := create("Reached"), create("Unreached")
	keptHome := broughtTo(t, kept, testworld.PathOn(pair.Host, recording), nil)
	keptOutpost := broughtTo(t, kept, testworld.PathOn("", recording), &pair.Host)

	remove(reached)
	requireGone(t, "the deleted profile's file on the home", reached.home)
	<-forgotten
	requireGone(t, "the deleted profile's file on the outpost", reached.onOutpost)

	mark := pair.App.EventCount()
	pair.Disconnect()
	outpostStateSince(pair.App, "outpost", protocol.OutpostStateLost, mark)
	remove(unreached)
	if _, err := os.Stat(unreached.onOutpost); err != nil {
		t.Fatalf("the unreachable outpost lost its file before it could hear of the deletion: %v", err)
	}
	redialOnce(pair.Home, pair.Reconnect)
	<-forgotten
	requireGone(t, "the file on an outpost that was unreachable when its profile was deleted", unreached.onOutpost)
	for _, path := range []string{keptHome, keptOutpost} {
		if _, err := os.Stat(path); err != nil {
			t.Errorf("deleting other profiles removed a kept profile's file: %v", err)
		}
	}
}
