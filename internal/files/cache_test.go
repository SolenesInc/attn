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
