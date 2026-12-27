package modules

import (
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
)

const inProfile = "profile-1"

func passes(string, Manifest) ([]Problem, error) { return nil, nil }

func boardFiles(row string) map[string]string {
	return map[string]string{
		"module.toml":    "name = \"board\"\ntitle = \"Board\"\n\n[screen.board]\nscript = \"board.luau\"\nplace = \"tile\"\n",
		"board.luau":     "return { render = function() end }\n",
		"parts/row.luau": "return " + row + "\n",
	}
}

func saveFiles(t *testing.T, folder string, files map[string]string) {
	t.Helper()
	for name, content := range files {
		path := filepath.Join(folder, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

// filesIn is every file under a folder by its path, with " *" after the name of an executable one.
func filesIn(t *testing.T, folder string) map[string]string {
	t.Helper()
	files := map[string]string{}
	err := filepath.WalkDir(folder, func(at string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		content, err := os.ReadFile(at)
		if err != nil {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		name, err := filepath.Rel(folder, at)
		if info.Mode().Perm()&0o111 != 0 {
			name += " *"
		}
		files[name] = string(content)
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	return files
}

func expectFiles(t *testing.T, when, folder string, want map[string]string) {
	t.Helper()
	if got := filesIn(t, folder); !reflect.DeepEqual(got, want) {
		t.Fatalf("%s the folder holds %q, want %q", when, got, want)
	}
}

func take(t *testing.T, s *Store, name string) Module {
	t.Helper()
	taken, err := s.Take(inProfile, name, Maker{Kind: MadeByFolder}, passes, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	return taken.Module
}

// versionsOf is each version by its number, with " not run" after one that did not run.
func versionsOf(m Module) string {
	var versions []string
	for _, v := range m.Versions {
		text := fmt.Sprint(v.Number)
		if v.NotRun {
			text += " not run"
		}
		versions = append(versions, text)
	}
	return strings.Join(versions, ", ")
}

func TestVersionsThatChangeOneFileHoldTheOthersOnce(t *testing.T) {
	root := t.TempDir()
	s := NewStore(root)
	folder := s.Folder(inProfile, "board")
	picture := strings.Repeat("a picture ", 10_000)
	saveFiles(t, folder, boardFiles("0"))
	saveFiles(t, folder, map[string]string{"logo.png": picture})
	want := int64(len(picture) + len(boardFiles("0")["module.toml"]) + len(boardFiles("0")["board.luau"]))
	var m Module
	for i := range 10 {
		row := boardFiles(fmt.Sprint(i))["parts/row.luau"]
		saveFiles(t, folder, map[string]string{"parts/row.luau": row})
		want += int64(len(row))
		m = take(t, s, "board")
	}
	if len(m.Versions) != 10 || m.StoredBytes != want {
		t.Fatalf("%d versions hold %d bytes, want 10 with %d: each unchanged file once", len(m.Versions), m.StoredBytes, want)
	}
	onDisk := int64(0)
	for name, content := range filesIn(t, filepath.Join(root, inProfile, ".versions", "board")) {
		if name != "versions.json" {
			onDisk += int64(len(content))
		}
	}
	if onDisk != want {
		t.Fatalf("the versions' files take %d bytes on disk, want the %d the module says", onDisk, want)
	}
}

const feedToml = "name = \"feed\"\ntitle = \"Feed\"\n\n[data.inbox]\n\n[program.sync]\nrun = [\"./sync\"]\nwhen = \"always\"\n"

func feedSource(t *testing.T, s *Store) Source {
	t.Helper()
	source, err := s.Running(inProfile, "feed")
	if err != nil {
		t.Fatal(err)
	}
	return source
}

func TestAProgramRunsAVersionsFilesWithTheirModes(t *testing.T) {
	s := NewStore(t.TempDir())
	folder := s.Folder(inProfile, "feed")
	saveFiles(t, folder, map[string]string{"module.toml": feedToml, "sync": "#!/bin/sh\n", "notes.txt": "notes"})
	sync := filepath.Join(folder, "sync")
	expectRun := func(version int, name string) {
		t.Helper()
		source := feedSource(t, s)
		dir, err := s.RunFolder(inProfile, "sync", source)
		if err != nil {
			t.Fatal(err)
		}
		if source.Version != version {
			t.Fatalf("version %d runs, want %d", source.Version, version)
		}
		expectFiles(t, fmt.Sprintf("for version %d", version), dir, map[string]string{"module.toml": feedToml, name: "#!/bin/sh\n", "notes.txt": "notes"})
	}
	take(t, s, "feed")
	expectRun(1, "sync")
	if err := os.Chmod(sync, 0o755); err != nil {
		t.Fatal(err)
	}
	take(t, s, "feed")
	expectRun(2, "sync *")
	if _, err := s.Undo(inProfile, "feed", nil, passes, time.Now()); err != nil {
		t.Fatal(err)
	}
	expectRun(1, "sync")
	expectFiles(t, "after undo", folder, map[string]string{"module.toml": feedToml, "sync": "#!/bin/sh\n", "notes.txt": "notes"})
}

// The history of a home that kept each version whole in a numbered folder, as attn wrote it until 2026-12.
const numberedHistory = `{
  "running": 3,
  "versions": [
    {"version": 1, "previous": 0, "applied_at": "2026-12-20T10:00:00Z", "made_by": {"kind": "person"}, "hash": "a"},
    {"version": 2, "previous": 1, "applied_at": "2026-12-20T11:00:00Z", "made_by": {"kind": "folder"}, "hash": "b"},
    {"version": 3, "previous": 2, "applied_at": "2026-12-20T12:00:00Z", "made_by": {"kind": "agent", "session": "s1"}, "hash": "c"}
  ]
}`

func TestAHistoryOfNumberedFoldersBecomesTheRunningVersionAndKeepsItsStartedPrograms(t *testing.T) {
	root := t.TempDir()
	s := NewStore(root)
	folder := s.Folder(inProfile, "feed")
	versions := filepath.Join(root, inProfile, ".versions")
	files := map[string]string{"module.toml": feedToml, "sync": "#!/bin/sh\n# 3\n"}
	for _, dir := range []string{folder, filepath.Join(versions, "feed", "3")} {
		saveFiles(t, dir, files)
		if err := fakeagent.WriteExecutable(filepath.Join(dir, "sync"), []byte(files["sync"]), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	for _, number := range []string{"1", "2"} {
		saveFiles(t, filepath.Join(versions, "feed", number), map[string]string{"module.toml": feedToml, "sync": "# " + number})
	}
	saveFiles(t, versions, map[string]string{
		"feed/versions.json": numberedHistory, ".next-feed/module.toml": feedToml, ".last-feed/module.toml": feedToml, ".last-feed/parts/.git/HEAD": "ref",
	})
	manifest, err := ParseManifest("feed", Files{"module.toml": []byte(feedToml)})
	if err != nil {
		t.Fatal(err)
	}
	before := Source{Name: "feed", Version: 3, Manifest: manifest, Files: Files{"module.toml": []byte(feedToml), "sync": []byte(files["sync"])}}
	start := before.StartOf(manifest.Programs[0])
	if err := s.SetStart(inProfile, "feed", "sync", &start); err != nil {
		t.Fatal(err)
	}

	if err := s.SetUp(inProfile, "feed", time.Now()); err != nil {
		t.Fatal(err)
	}
	m := take(t, s, "feed")
	if m.Running != 1 || versionsOf(m) != "1" || m.Versions[0].MadeBy.Session != "s1" || m.Versions[0].AppliedAt.Hour() != 12 {
		t.Fatalf("the old history became %+v, want version 3 as version 1, the one that runs", m)
	}
	source := feedSource(t, s)
	dir, err := s.RunFolder(inProfile, "sync", source)
	if err != nil {
		t.Fatal(err)
	}
	expectFiles(t, "for a program", dir, map[string]string{"module.toml": feedToml, "sync *": files["sync"]})
	started, err := s.Starts(inProfile, "feed")
	if err != nil || !source.Keeps(source.Manifest.Programs[0], started["sync"]) {
		t.Fatalf("the started program is recorded as %+v (%v), want the files that run now", started, err)
	}
	for _, gone := range []string{"feed/1", "feed/2", "feed/3", ".next-feed"} {
		if _, err := os.Stat(filepath.Join(versions, gone)); !errors.Is(err, fs.ErrNotExist) {
			t.Errorf("%s is still there (%v)", gone, err)
		}
	}
	if _, err := os.Stat(filepath.Join(versions, ".last-feed", "parts", ".git", "HEAD")); err != nil {
		t.Errorf("the person's .git in a folder the old home swapped is gone: %v", err)
	}
}

func TestAnOldHistoryWhoseRunningVersionCannotBeReadStaysUntilItCan(t *testing.T) {
	root := t.TempDir()
	s := NewStore(root)
	folder, versions := s.Folder(inProfile, "feed"), filepath.Join(root, inProfile, ".versions", "feed")
	for _, number := range []string{"1", "2", "3"} {
		saveFiles(t, filepath.Join(versions, number), map[string]string{"module.toml": feedToml, "sync": "# " + number})
	}
	saveFiles(t, versions, map[string]string{"versions.json": numberedHistory})
	saveFiles(t, folder, map[string]string{"module.toml": feedToml, "sync": "# the person's"})
	saveFiles(t, s.Folder(inProfile, "board"), boardFiles("1"))
	take(t, s, "board")
	old, mine := filesIn(t, versions), filesIn(t, folder)

	unreadable := filepath.Join(versions, "3", "sync")
	if err := os.Chmod(unreadable, 0); err != nil {
		t.Fatal(err)
	}
	if err := s.SetUp(inProfile, "feed", time.Now()); err == nil || !strings.Contains(err.Error(), "version 3 of feed") {
		t.Fatalf("setting up over a version attn cannot read = %v, want it to name version 3", err)
	}
	if _, err := s.Take(inProfile, "feed", Maker{Kind: MadeByFolder}, passes, time.Now()); err == nil {
		t.Fatal("a take ran the folder over a history attn cannot read")
	}
	if _, err := s.New(inProfile, "feed", Files{"module.toml": []byte(feedToml)}); err == nil {
		t.Fatal("a new module took the place of one whose history attn cannot read")
	}
	listed, err := s.List(inProfile)
	if err != nil {
		t.Fatal(err)
	}
	for _, m := range listed {
		if m.Name == "feed" && len(m.Problems) == 0 || m.Name == "board" && m.Running != 1 {
			t.Errorf("listed %+v, want the problem on feed alone and board running", m)
		}
	}
	if err := os.Chmod(unreadable, 0o644); err != nil {
		t.Fatal(err)
	}
	expectFiles(t, "after it was refused", versions, old)
	expectFiles(t, "after it was refused", folder, mine)

	if err := s.SetUp(inProfile, "feed", time.Now()); err != nil {
		t.Fatal(err)
	}
	if source := feedSource(t, s); source.Version != 1 || string(source.Files["sync"]) != "# 3" {
		t.Fatalf("once it can be read version %d runs with %q, want version 3's files as version 1", source.Version, source.Files["sync"])
	}
}

func TestAnOldHistoryWithoutItsRunningVersionStartsAgainFromTheFolder(t *testing.T) {
	root := t.TempDir()
	s := NewStore(root)
	saveFiles(t, filepath.Join(root, inProfile, ".versions", "feed"), map[string]string{"versions.json": numberedHistory})
	saveFiles(t, s.Folder(inProfile, "feed"), map[string]string{"module.toml": feedToml, "sync": "# the person's"})
	if err := s.SetUp(inProfile, "feed", time.Now()); err != nil {
		t.Fatal(err)
	}
	if m := take(t, s, "feed"); m.Running != 1 || versionsOf(m) != "1" {
		t.Fatalf("version %d of %s runs, want the folder's files as version 1", m.Running, versionsOf(m))
	}
}

func TestAStoredFileThatAPowerCutEmptiedIsWrittenAgainByTheNextVersionWithIt(t *testing.T) {
	root := t.TempDir()
	s := NewStore(root)
	folder := s.Folder(inProfile, "board")
	saveFiles(t, folder, boardFiles("1"))
	take(t, s, "board")
	stored := filepath.Join(root, inProfile, ".versions", "board", "files")
	for name := range filesIn(t, stored) {
		if err := os.Truncate(filepath.Join(stored, name), 0); err != nil {
			t.Fatal(err)
		}
	}
	saveFiles(t, folder, boardFiles("2"))
	take(t, s, "board")
	saveFiles(t, folder, boardFiles("3"))
	take(t, s, "board")
	if _, err := s.Undo(inProfile, "board", nil, passes, time.Now()); err != nil {
		t.Fatal(err)
	}
	expectFiles(t, "after undo", folder, boardFiles("2"))
}

// stopWriting makes a write of the module stop at a subfolder attn may not write in, as a home that stops there does.
func stopWriting(t *testing.T, subfolder string, write func() error) {
	t.Helper()
	if err := os.Chmod(subfolder, 0o555); err != nil {
		t.Fatal(err)
	}
	if err := write(); !errors.Is(err, fs.ErrPermission) {
		t.Fatalf("writing in a subfolder attn may not write in = %v, want it to stop there", err)
	}
	if err := os.Chmod(subfolder, 0o755); err != nil {
		t.Fatal(err)
	}
}

func TestAWriteThatStoppedPartWayIsFinishedByTheNextSetUp(t *testing.T) {
	root := t.TempDir()
	s := NewStore(root)
	folder := s.Folder(inProfile, "board")
	first := boardFiles("1")
	saveFiles(t, folder, first)
	take(t, s, "board")
	second := boardFiles("2")
	second["board.luau"] += "-- 2\n"
	second["more/extra.luau"] = "return 2\n"
	saveFiles(t, folder, second)
	take(t, s, "board")
	unsaved := maps.Clone(second)
	unsaved["board.luau"] = "return broken = \n"
	saveFiles(t, folder, unsaved)

	stopWriting(t, filepath.Join(folder, "parts"), func() error {
		_, err := s.Undo(inProfile, "board", nil, passes, time.Now())
		return err
	})
	mix := filesIn(t, folder)
	if reflect.DeepEqual(mix, first) || reflect.DeepEqual(mix, unsaved) {
		t.Fatalf("the write stopped with %q in the folder, want a mix of two versions", mix)
	}

	s = NewStore(root)
	if err := s.SetUp(inProfile, "board", time.Now()); err != nil {
		t.Fatal(err)
	}
	expectFiles(t, "after the next set up", folder, first)
	m := take(t, s, "board")
	if m.Running != 1 || versionsOf(m) != "1, 2, 3 not run, 4 not run" {
		t.Fatalf("after the next set up version %d of %s runs, want version 1, with what the folder held and the mix kept", m.Running, versionsOf(m))
	}
	for number, files := range map[int]map[string]string{3: unsaved, 4: mix} {
		if _, err := s.Undo(inProfile, "board", &number, func(string, Manifest) ([]Problem, error) { return []Problem{{Text: "broken"}}, nil }, time.Now()); err != nil {
			t.Fatal(err)
		}
		expectFiles(t, fmt.Sprintf("with version %d back", number), folder, files)
	}
}

func TestABuiltInWhoseWriteStoppedPartWayFollowsTheNextUpdate(t *testing.T) {
	ships := shippedBuiltIns
	t.Cleanup(func() { shippedBuiltIns = ships })
	update := func(files map[string]string) {
		shipped := contents{Files: Files{}}
		for name, content := range files {
			shipped.Files[name] = []byte(content)
		}
		shippedBuiltIns = func() map[string]shippedModule {
			return map[string]shippedModule{"sessions": {contents: shipped, hash: shipped.hash()}}
		}
	}
	files := func(version string) map[string]string {
		return map[string]string{
			"module.toml":     "name = \"sessions\"\ntitle = \"Sessions " + version + "\"\n",
			"rows.luau":       "return " + version + "\n",
			"views/list.luau": "return " + version + "\n",
		}
	}
	root := t.TempDir()
	s := NewStore(root)
	folder := s.Folder(inProfile, "sessions")
	setUp := func() error { return s.SetUp(inProfile, "sessions", time.Now()) }
	first := files("1")
	first["dropped.luau"] = "return 1\n"
	update(first)
	if err := setUp(); err != nil {
		t.Fatal(err)
	}

	update(files("2"))
	stopWriting(t, filepath.Join(folder, "views"), setUp)
	s = NewStore(root)
	if err := setUp(); err != nil {
		t.Fatal(err)
	}
	expectFiles(t, "after the next set up", folder, files("2"))

	update(files("3"))
	if err := setUp(); err != nil {
		t.Fatal(err)
	}
	expectFiles(t, "after the next update of attn", folder, files("3"))
	if m := take(t, s, "sessions"); m.Running != 0 || versionsOf(m) != "1 not run" {
		t.Fatalf("version %d of %s runs, want the built-in, with the mix alone kept", m.Running, versionsOf(m))
	}
}

func TestUndoReplacesAFileThePersonMadeReadOnly(t *testing.T) {
	s := NewStore(t.TempDir())
	folder := s.Folder(inProfile, "board")
	for _, row := range []string{"1", "2"} {
		saveFiles(t, folder, boardFiles(row))
		take(t, s, "board")
	}
	if err := os.Chmod(filepath.Join(folder, "parts", "row.luau"), 0o444); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Undo(inProfile, "board", nil, passes, time.Now()); err != nil {
		t.Fatal(err)
	}
	expectFiles(t, "after undo", folder, boardFiles("1"))

	saveFiles(t, folder, boardFiles("3"))
	if m := take(t, s, "board"); m.Running != 3 || versionsOf(m) != "1, 2, 3" {
		t.Fatalf("after the next save version %d of %s runs, want the save as version 3", m.Running, versionsOf(m))
	}
}

func TestUndoLeavesWhatIsNoPartOfTheModuleAndRemovesOnlyFoldersItEmpties(t *testing.T) {
	s := NewStore(t.TempDir())
	folder := s.Folder(inProfile, "board")
	saveFiles(t, folder, boardFiles("1"))
	take(t, s, "board")
	saveFiles(t, folder, map[string]string{"emptied/deep/a.luau": "return 1\n", "shared/b.luau": "return 1\n"})
	take(t, s, "board")
	others := map[string]string{".env": "KEY=1", ".git/HEAD": "ref", "parts/.env": "KEY=2", "parts/row.luau~": "copy", "shared/#b.luau#": "copy"}
	saveFiles(t, folder, others)

	if _, err := s.Undo(inProfile, "board", nil, passes, time.Now()); err != nil {
		t.Fatal(err)
	}
	want := boardFiles("1")
	maps.Copy(want, others)
	expectFiles(t, "after undo", folder, want)
	if _, err := os.Stat(filepath.Join(folder, "emptied")); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("the subfolder undo emptied is still there (%v)", err)
	}
}
