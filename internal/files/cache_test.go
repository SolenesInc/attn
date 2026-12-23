package files_test

import (
	"context"
	"io"
	"io/fs"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"testing/iotest"
	"time"

	"github.com/victorarias/attn/internal/files"
)

type sourceFile struct {
	info    files.Info
	content io.Reader
}

func (f sourceFile) Info() files.Info { return f.info }

func (f sourceFile) Read(context.Context, int64, int64) (io.ReadCloser, error) {
	return io.NopCloser(f.content), nil
}

func fileOf(name string, bytes int) sourceFile {
	return sourceFile{info: files.Info{Name: name, Bytes: int64(bytes), Version: "1"}, content: strings.NewReader(strings.Repeat("x", bytes))}
}

func filesUnder(t *testing.T, folder string) []string {
	t.Helper()
	var names []string
	if err := filepath.WalkDir(folder, func(_ string, entry fs.DirEntry, err error) error {
		if err == nil && !entry.IsDir() {
			names = append(names, entry.Name())
		}
		return err
	}); err != nil {
		t.Fatal(err)
	}
	slices.Sort(names)
	return names
}

func TestTheCacheMakesRoomByLettingTheOldestUseLeaveFirst(t *testing.T) {
	now := time.Now()
	cache := &files.Cache{Folder: t.TempDir(), Limit: 10, Now: func() time.Time { now = now.Add(time.Minute); return now }}
	put := func(file sourceFile) error {
		_, err := cache.Put(t.Context(), files.Key{Profile: "p", Machine: "m", Path: "/" + file.info.Name, Version: "1"}, file)
		return err
	}
	for _, step := range []struct {
		file sourceFile
		held []string
	}{
		{fileOf("a", 4), []string{"a"}},
		{fileOf("b", 4), []string{"a", "b"}},
		{fileOf("a", 4), []string{"a", "b"}},
		{fileOf("c", 4), []string{"a", "c"}},
		{fileOf("d", 2), []string{"a", "c", "d"}},
		{fileOf("whole", 10), []string{"whole"}},
	} {
		if err := put(step.file); err != nil {
			t.Fatal(err)
		}
		if held := filesUnder(t, cache.Folder); !slices.Equal(held, step.held) {
			t.Fatalf("after %s the cache holds %v, want %v", step.file.info.Name, held, step.held)
		}
	}
	if err := put(fileOf("larger", 11)); err == nil {
		t.Error("a file larger than the whole cache was taken")
	}
	cut := fileOf("cut", 6)
	cut.content = io.MultiReader(strings.NewReader("xxx"), iotest.ErrReader(files.ErrCutShort))
	if err := put(cut); err == nil {
		t.Error("a file whose stream was cut short was taken")
	}
	if held := filesUnder(t, cache.Folder); !slices.Equal(held, []string{"whole"}) {
		t.Errorf("after two refused files the cache holds %v, want only what it held before", held)
	}
}

func TestCopiesThatLastLeaveOnlyWhenNothingElseMakesRoom(t *testing.T) {
	now := time.Now()
	cache := &files.Cache{Folder: t.TempDir(), Limit: 10, Now: func() time.Time { now = now.Add(time.Minute); return now },
		Lasts: func(owner string) (bool, error) { return owner == "open", nil }}
	copyOf := func(owner, name, version string) files.Key {
		return files.Key{Profile: "p", Owner: owner, Machine: "m", Path: "/" + name, Version: version}
	}
	keep := func(owner, name, version string, bytes int) {
		t.Helper()
		if err := cache.Keep(t.Context(), copyOf(owner, name, version), fileOf(name, bytes)); err != nil {
			t.Fatal(err)
		}
	}
	requireKept := func(when string, want ...string) {
		t.Helper()
		var held []string
		for _, key := range []files.Key{copyOf("open", "a", ""), copyOf("open", "b", ""), copyOf("closed", "c", "")} {
			kept, found, err := cache.Kept(key)
			if err != nil {
				t.Fatal(err)
			}
			if found {
				held = append(held, kept.Name+kept.Key.Version)
			}
		}
		if !slices.Equal(held, want) {
			t.Fatalf("%s the cache keeps %v, want %v", when, held, want)
		}
	}

	keep("open", "a", "1", 4)
	keep("closed", "c", "1", 4)
	requireKept("at first", "a1", "c1")
	keep("open", "b", "1", 4)
	requireKept("when an open ask needs room", "a1", "b1")
	keep("open", "a", "2", 4)
	requireKept("after a new version", "a2", "b1")
	now = now.Add(8 * 24 * time.Hour)
	if err := cache.Prune(); err != nil {
		t.Fatal(err)
	}
	requireKept("after 8 days", "a2", "b1")
	if _, err := cache.Put(t.Context(), files.Key{Profile: "p", Machine: "m", Path: "/whole", Version: "1"}, fileOf("whole", 10)); err != nil {
		t.Fatal(err)
	}
	requireKept("when only the open asks' copies are left to leave")
	if err := cache.Keep(t.Context(), copyOf("open", "large", "1"), sourceFile{info: files.Info{Name: "large", Bytes: files.KeptCopyLimit + 1}}); err == nil {
		t.Error("a file past the limit of a kept copy was kept")
	}
}
