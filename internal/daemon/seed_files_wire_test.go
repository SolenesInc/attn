package daemon_test

import (
	"bytes"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestASeedOwnsTheDirectVisibleFilesCopiedIntoItsFolder(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()
	root := seedFilesNotebook(t, w)
	seed := plantSeedAs(t, cli, "", "Durable files")
	worktree := filepath.Join(t.TempDir(), "worktree")
	source := seedFilesWrite(t, worktree, "cover image.bin", []byte{0, 1, 2, 0xff})

	copied := seedFilesTransfer(t, cli, seed, "copy", source, "", "")
	folder := filepath.Join(root, "seeds", seed)
	if copied.RelativeTarget != "cover%20image.bin" || copied.DestinationPath != filepath.Join(folder, "cover image.bin") {
		t.Fatalf("the copy landed at %s as %s, want %s in the seed's folder", copied.DestinationPath, copied.RelativeTarget, "cover image.bin")
	}
	if got, err := os.ReadFile(copied.DestinationPath); err != nil || !bytes.Equal(got, []byte{0, 1, 2, 0xff}) {
		t.Errorf("the seed's copy holds %v (%v), want the source's bytes", got, err)
	}
	if _, err := os.Stat(source); err != nil {
		t.Errorf("the copy took the source away: %v", err)
	}

	seedFilesWrite(t, folder, "direct.pdf", []byte("pdf"))
	seedFilesWrite(t, folder, ".seed-transfer-hidden", []byte("stage"))
	if err := os.Mkdir(filepath.Join(folder, "folder"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(folder, "direct.pdf"), filepath.Join(folder, "linked.pdf")); err != nil {
		t.Fatal(err)
	}
	want := []string{"cover image.bin", "direct.pdf"}
	seedFilesListed(t, cli, seed, "with hidden, folder and linked entries beside them", want...)

	if err := os.RemoveAll(worktree); err != nil {
		t.Fatal(err)
	}
	if retried := seedFilesTransfer(t, cli, seed, "copy", source, "", ""); !retried.Recovered {
		t.Errorf("retrying the copy after its worktree was deleted = %+v, want it recovered", retried)
	}
	seedFilesListed(t, cli, seed, "after the retry", want...)
	lifeMove(t, cli, "", seed, "harvest", "verified", "")
	seedFilesListed(t, cli, seed, "after the harvest", want...)

	report := seedFilesWrite(t, t.TempDir(), "report.bin", []byte("first"))
	seedFilesTransfer(t, cli, seed, "copy", report, "", "")
	detached := filepath.Join(t.TempDir(), "report.bin")
	seedFilesTransfer(t, cli, seed, "detach", "", "report.bin", detached)
	seedFilesWrite(t, filepath.Dir(report), "report.bin", []byte("second"))
	if fresh := seedFilesTransfer(t, cli, seed, "copy", report, "", ""); fresh.Recovered {
		t.Errorf("copying the changed source after a detach = %+v, want a fresh copy", fresh)
	}
	for path, body := range map[string]string{filepath.Join(folder, "report.bin"): "second", detached: "first", report: "second"} {
		if got, err := os.ReadFile(path); err != nil || string(got) != body {
			t.Errorf("%s holds %q (%v), want %q", path, got, err, body)
		}
	}
	if err := os.Remove(report); err != nil {
		t.Fatal(err)
	}
	if retried := seedFilesTransfer(t, cli, seed, "copy", report, "", ""); !retried.Recovered {
		t.Errorf("retrying the fresh copy after its source was removed = %+v, want it recovered", retried)
	}
}

func TestMovingAGitTrackedFileIntoASeedIsRefusedBeforeAnythingIsStored(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()
	root := seedFilesNotebook(t, w)
	seed := plantSeedAs(t, cli, "", "Durable files")
	repo := newRepo(t, "repo")
	commitFile(t, repo, "tracked.bin", "tracked")
	linked := filepath.Join(filepath.Dir(repo), "linked")
	runGit(t, repo, "worktree", "add", "-b", "seed-file-test", linked)
	staged := seedFilesWrite(t, repo, "staged.bin", []byte("staged"))
	runGit(t, repo, "add", "staged.bin")

	for _, source := range []string{filepath.Join(repo, "tracked.bin"), filepath.Join(linked, "tracked.bin"), staged} {
		_, err := cli.SeedFileTransfer("", seed, "move", source, "", "", nil)
		want := filepath.Base(source) + " is tracked by Git. Make the file untracked in Git first, then run this command again. Use --copy if it should remain tracked."
		if err == nil || !strings.HasSuffix(err.Error(), ": "+want) {
			t.Errorf("moving %s = %v, want %q", source, err, want)
		}
		if _, err := os.Stat(source); err != nil {
			t.Errorf("the refused move touched %s: %v", source, err)
		}
	}
	if _, err := os.Stat(filepath.Join(root, "seeds", seed)); !os.IsNotExist(err) {
		t.Errorf("the refused moves created the seed's folder: %v", err)
	}
}

func TestAttachingANameTheSeedHoldsReplacesItsFile(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()
	root := seedFilesNotebook(t, w)
	seed := plantSeedAs(t, cli, "", "Durable files")
	folder := filepath.Join(root, "seeds", seed)
	holds := func(when, want string) {
		t.Helper()
		if got, err := os.ReadFile(filepath.Join(folder, "out.txt")); err != nil || string(got) != want {
			t.Errorf("%s the seed's out.txt holds %q (%v), want %q", when, got, err, want)
		}
		entries, err := os.ReadDir(folder)
		if err != nil || len(entries) != 1 {
			t.Errorf("%s the seed's folder holds %v (%v), want only out.txt", when, entries, err)
		}
	}
	transfer := func(operation, source string) *protocol.SeedFileTransferResult {
		t.Helper()
		return seedFilesTransfer(t, cli, seed, operation, source, "", "")
	}

	first := seedFilesWrite(t, filepath.Join(t.TempDir(), "a"), "out.txt", []byte("first"))
	if fresh := transfer("copy", first); fresh.Recovered || protocol.Deref(fresh.Replaced) {
		t.Errorf("the first copy = %+v, want neither recovered nor replaced", fresh)
	}
	seedFilesWrite(t, filepath.Dir(first), "out.txt", []byte("first, changed"))
	if changed := transfer("copy", first); changed.Recovered || !protocol.Deref(changed.Replaced) {
		t.Errorf("copying the changed source = %+v, want it replaced", changed)
	}
	holds("after copying the changed source", "first, changed")
	if again := transfer("copy", first); !again.Recovered || protocol.Deref(again.Replaced) {
		t.Errorf("copying the unchanged source again = %+v, want a recovered no-op", again)
	}

	other := seedFilesWrite(t, filepath.Join(t.TempDir(), "b"), "out.txt", []byte("from another source"))
	if replaced := transfer("copy", other); !protocol.Deref(replaced.Replaced) {
		t.Errorf("copying another source with the same name = %+v, want it replaced", replaced)
	}
	holds("after copying another source", "from another source")
	transfer("copy", first)
	holds("after copying the first source back over it", "first, changed")

	moved := seedFilesWrite(t, filepath.Join(t.TempDir(), "c"), "out.txt", []byte("moved"))
	if replaced := transfer("move", moved); !protocol.Deref(replaced.Replaced) {
		t.Errorf("moving another source with the same name = %+v, want it replaced", replaced)
	}
	holds("after the move", "moved")
	seedFilesWrite(t, filepath.Dir(moved), "out.txt", []byte("moved again"))
	transfer("move", moved)
	holds("after moving a new file from the same path", "moved again")
	if _, err := os.Lstat(moved); !os.IsNotExist(err) {
		t.Errorf("the moved source survived: %v", err)
	}
	seedFilesListed(t, cli, seed, "after the replacements", "out.txt")
}

func TestSeedFileTransfersNeverClobberOutsideOrFollowLinks(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()
	root := seedFilesNotebook(t, w)
	seed := plantSeedAs(t, cli, "", "Durable files")
	folder := filepath.Join(root, "seeds", seed)
	real := seedFilesWrite(t, t.TempDir(), "real.bin", []byte("real"))

	outside := t.TempDir()
	if err := os.MkdirAll(root, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(root, "seeds")); err != nil {
		t.Fatal(err)
	}
	_, err := cli.SeedFileTransfer("", seed, "copy", real, "", "", nil)
	lifeRefusal(t, "a copy through a linked seeds folder", err, "not a real directory")
	if _, err := os.Stat(filepath.Join(outside, seed)); !os.IsNotExist(err) {
		t.Errorf("the refused copy wrote through the link: %v", err)
	}
	if err := os.Remove(filepath.Join(root, "seeds")); err != nil {
		t.Fatal(err)
	}

	first := seedFilesWrite(t, filepath.Join(t.TempDir(), "a"), "same.bin", []byte("first"))
	seedFilesTransfer(t, cli, seed, "copy", first, "", "")
	occupied := seedFilesWrite(t, t.TempDir(), "same.bin", []byte("outside"))
	link := filepath.Join(t.TempDir(), "linked.bin")
	if err := os.Symlink(real, link); err != nil {
		t.Fatal(err)
	}
	for _, refusal := range []struct {
		name                                     string
		operation, source, filename, destination string
		want                                     string
	}{
		{"a detach onto an existing file", "detach", "", "same.bin", occupied, "already exists"},
		{"a copy of a link", "copy", link, "", "", "not a regular file"},
		{"a copy under an escaping name", "copy", real, "../escape.bin", "", "not the name of a visible file directly in the seed's folder"},
	} {
		_, err := cli.SeedFileTransfer("", seed, refusal.operation, refusal.source, refusal.filename, refusal.destination, nil)
		lifeRefusal(t, refusal.name, err, refusal.want)
	}
	for path, body := range map[string]string{filepath.Join(folder, "same.bin"): "first", occupied: "outside"} {
		if got, err := os.ReadFile(path); err != nil || string(got) != body {
			t.Errorf("after the refusals %s holds %q (%v), want %q", path, got, err, body)
		}
	}
	if _, err := os.Stat(filepath.Join(filepath.Dir(folder), "escape.bin")); !os.IsNotExist(err) {
		t.Errorf("the escaping name was written beside the seed's folder: %v", err)
	}
	seedFilesListed(t, cli, seed, "after the refusals", "same.bin")
}

func TestASeedsFileOpensByItsAddressOnlyInTheSeedsProfile(t *testing.T) {
	w := newWorld(t)
	app, cli := w.TrustedApp(), w.Client()
	root := seedFilesNotebook(t, w)
	seed := plantSeedAs(t, cli, "", "Durable files")
	seedFilesTransfer(t, cli, seed, "copy", seedFilesWrite(t, t.TempDir(), "cover art.png", []byte("png")), "", "")
	folder := filepath.Join(root, "seeds", seed)
	picture := filepath.Join(folder, "cover art.png")
	if err := os.Symlink(picture, filepath.Join(folder, "linked.png")); err != nil {
		t.Fatal(err)
	}

	opened := openedFile(t, app, testworld.SeedFileOf(seed, "cover art.png"))
	if opened.MediaType != "image/png" || protocol.Deref(opened.PathHere) != picture || opened.Place.Host != nil || opened.Place.Path != picture {
		t.Errorf("the seed's picture opened as %+v, want image/png at %s on this machine", opened, picture)
	}
	if got := w.ReadFile(app, testworld.SeedFileOf(seed, "cover art.png")); string(got) != "png" {
		t.Errorf("the seed's picture holds %q, want the PNG's bytes", got)
	}
	for _, name := range []string{"../cover art.png", "linked.png", "gone.png", ""} {
		if unsafe := testworld.OpenFile(app, testworld.SeedFileOf(seed, name)); unsafe.Success || protocol.Deref(unsafe.Error) == "" {
			t.Errorf("the seed's file %q = %+v, want it refused with a reason", name, unsafe)
		}
	}
	outside := w.TrustedApp(string(createProfile(app, "Other").ID))
	if opened := testworld.OpenFile(outside, testworld.SeedFileOf(seed, "cover art.png")); opened.Success || !strings.Contains(protocol.Deref(opened.Error), "belongs to profile") {
		t.Errorf("another profile opening the seed's file answered success=%v %q, want it refused", opened.Success, protocol.Deref(opened.Error))
	}

	elsewhere := filepath.Join(t.TempDir(), "elsewhere")
	if err := os.Rename(folder, elsewhere); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(elsewhere, folder); err != nil {
		t.Fatal(err)
	}
	if opened := testworld.OpenFile(app, testworld.SeedFileOf(seed, "cover art.png")); opened.Success || !strings.Contains(protocol.Deref(opened.Error), "not a real directory") {
		t.Errorf("a seed folder that links out of the Notebook answered success=%v %q, want it refused", opened.Success, protocol.Deref(opened.Error))
	}
}

func TestEditsMadeDirectlyInASeedFolderReachTheGarden(t *testing.T) {
	w := newWorld(t)
	w.closeWatchWindows()
	cli := w.Client()
	root := seedFilesNotebook(t, w)
	seed := plantSeedAs(t, cli, "", "Durable files")
	seedFilesTransfer(t, cli, seed, "copy", seedFilesWrite(t, t.TempDir(), "kept.bin", []byte("kept")), "", "")
	folder := filepath.Join(root, "seeds", seed)

	for _, edit := range []struct {
		name    string
		changed string
		apply   func() error
		want    []string
	}{
		{"an added file", "direct.bin", func() error { return os.WriteFile(filepath.Join(folder, "direct.bin"), []byte("one"), 0o644) }, []string{"direct.bin", "kept.bin"}},
		{"a renamed file", "renamed.bin", func() error {
			return os.Rename(filepath.Join(folder, "direct.bin"), filepath.Join(folder, "renamed.bin"))
		}, []string{"kept.bin", "renamed.bin"}},
		{"a deleted file", "renamed.bin", func() error { return os.Remove(filepath.Join(folder, "renamed.bin")) }, []string{"kept.bin"}},
	} {
		watcher := w.App()
		if err := edit.apply(); err != nil {
			t.Fatal(err)
		}
		testworld.Await(watcher, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
			return slices.ContainsFunc(m.Paths, func(p string) bool { return strings.HasSuffix(p, edit.changed) })
		})
		testworld.Await(watcher, protocol.EventGardenSeedsChanged, func(protocol.WebSocketEvent) bool { return true })
		seedFilesListed(t, cli, seed, "after "+edit.name, edit.want...)
	}
	if info, err := os.Stat(folder); err != nil || !info.IsDir() {
		t.Errorf("the seed's folder did not outlive its files: %v", err)
	}
}

func TestTheDaemonStartsAndServesBesideAnUnreadableSeedFolder(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()
	root := seedFilesNotebook(t, w)
	unreadable := plantSeedAs(t, cli, "", "Unreadable durable files")
	healthy := plantSeedAs(t, cli, "", "Healthy durable files")
	seedFilesTransfer(t, cli, healthy, "copy", seedFilesWrite(t, t.TempDir(), "kept.bin", []byte("kept")), "", "")
	if err := os.Symlink(t.TempDir(), filepath.Join(root, "seeds", unreadable)); err != nil {
		t.Fatal(err)
	}

	w.restart()
	if seeds := w.App().Initial.Seeds; len(seeds) != 2 {
		t.Errorf("after the restart the app sees %d seeds, want both", len(seeds))
	}
	seedFilesListed(t, w.Client(), healthy, "after the restart", "kept.bin")
}

func seedFilesWrite(t *testing.T, dir, name string, content []byte) string {
	t.Helper()
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, name)
	if err := os.WriteFile(path, content, 0o640); err != nil {
		t.Fatal(err)
	}
	return path
}

func seedFilesTransfer(t *testing.T, cli *client.Client, seedID, operation, source, filename, destination string) *protocol.SeedFileTransferResult {
	t.Helper()
	result, err := cli.SeedFileTransfer("", seedID, operation, source, filename, destination, nil)
	if err != nil {
		t.Fatalf("%s %s%s into %s: %v", operation, source, filename, seedID, err)
	}
	return result
}

func seedFilesListed(t *testing.T, cli *client.Client, seedID, when string, want ...string) {
	t.Helper()
	var got []string
	for _, file := range lifeShow(t, cli, seedID).Files {
		got = append(got, file.Filename)
	}
	if !slices.Equal(got, want) {
		t.Errorf("%s the seed lists files %q, want %q", when, got, want)
	}
}

func seedFilesMarkdown(path string) *protocol.SeedLinkedDocument {
	return &protocol.SeedLinkedDocument{Kind: "markdown_file", Path: protocol.Ptr(path)}
}

func seedFilesAttach(t *testing.T, cli *client.Client, seedID, path string) {
	t.Helper()
	if _, err := cli.SeedNote("", seedID, "", "attach", false, seedFilesMarkdown(path)); err != nil {
		t.Fatalf("attach %s to %s: %v", path, seedID, err)
	}
	if references := lifeShow(t, cli, seedID).References; !slices.ContainsFunc(references, func(r protocol.SeedLinkedDocument) bool {
		return protocol.Deref(r.Path) == path
	}) {
		t.Fatalf("after attaching %s the seed references %+v", path, references)
	}
}

func seedFilesNotebook(t *testing.T, w *world) string {
	t.Helper()
	root := filepath.Join(w.Dir, "notebook")
	if err := os.MkdirAll(root, 0o700); err != nil {
		t.Fatal(err)
	}
	return root
}

func TestSeedFileChangesMadeWhileTheDaemonWasDownReachTheGardenAtStart(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		cli := w.Client()
		root := seedFilesNotebook(t, w)
		seeds := map[string]string{}
		for _, name := range []string{"rewritten", "added", "removed", "untouched"} {
			seeds[name] = plantSeedAs(t, cli, "", name)
			seedFilesTransfer(t, cli, seeds[name], "copy", seedFilesWrite(t, t.TempDir(), "kept.bin", []byte("kept")), "", "")
		}
		folder := func(name string) string { return filepath.Join(root, "seeds", seeds[name]) }
		w.settle()
		const changed = "garden.seed.file.changed"
		baseline := producedBy(busStatus(t, w.App()), changed)
		w.stop()

		rewritten := filepath.Join(folder("rewritten"), "kept.bin")
		before, err := os.Stat(rewritten)
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(rewritten, []byte("same"), 0o640); err != nil {
			t.Fatal(err)
		}
		if err := os.Chtimes(rewritten, before.ModTime(), before.ModTime()); err != nil {
			t.Fatal(err)
		}
		seedFilesWrite(t, folder("added"), "direct.bin", []byte("direct"))
		if err := os.Remove(filepath.Join(folder("removed"), "kept.bin")); err != nil {
			t.Fatal(err)
		}

		w.start()
		w.settle()
		announced := producedBy(busStatus(t, w.App()), changed)
		if announced-baseline != 3 {
			t.Errorf("a start after one seed's file was rewritten, one gained a file and one lost its file announced %d seed file changes, want 3", announced-baseline)
		}
		w.restart()
		w.settle()
		if again := producedBy(busStatus(t, w.App()), changed); again != announced {
			t.Errorf("a restart with no seed file changes announced %d seed file changes, want none", again-announced)
		}
	})
}
