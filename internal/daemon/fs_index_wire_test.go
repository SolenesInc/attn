package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func fsAskIndex(p *testworld.Peer, root string, extensions ...string) protocol.FsIndexResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsIndexResultMessage](p, protocol.EventFsIndexResult, func(id *string) any {
		return protocol.FsIndexMessage{Cmd: protocol.CmdFsIndex, RequestID: id, Root: fsRoot(root), Extensions: extensions}
	})
}

func TestAnIndexOfAFolderAroundTheDataFolderNamesNothingInsideIt(t *testing.T) {
	w, beside := newFsWorldWithAFolderBesideIt(t)
	app, around := pickerApp(w), filepath.Dir(w.Dir)
	notebook := filepath.Join(beside, "notebook")
	if saved := notebookSetting(app, "notebook.root", notebook); !protocol.Deref(saved.Success) {
		t.Fatalf("setting the Notebook folder: %s", protocol.Deref(saved.Error))
	}
	notebookEffectiveRoot(app, notebook)
	fsWriteFile(t, filepath.Join(w.Dir, "asks", "kept.txt"), []byte("kept"))
	fsWriteFile(t, filepath.Join(beside, "open.txt"), []byte("ordinary"))

	namesOnlyWhatIsOutside := func(what string) {
		t.Helper()
		indexed := fsAskIndex(app, around)
		inside := slices.DeleteFunc(slices.Clone(indexed.Files), func(file string) bool { return !strings.HasPrefix(file, filepath.Base(w.Dir)+"/") })
		if !indexed.Success || len(inside) > 0 || !slices.Contains(indexed.Files, filepath.Base(beside)+"/open.txt") {
			t.Errorf("indexing %s = %v (%s), want the ordinary file and nothing in the data folder", what, indexed.Files, protocol.Deref(indexed.Error))
		}
	}
	namesOnlyWhatIsOutside("the folder around the data folder")
	runGit(t, around, "init", "-b", "main")
	namesOnlyWhatIsOutside("it as a repository")
}

func TestFsIndexListsWhatAnEditorWouldOpen(t *testing.T) {
	w := newFsWorld(t)
	app := pickerApp(w)
	fsNotebookRoot(t, w)

	plain := fsDir(t, "plain")
	for _, rel := range []string{"top.md", "nested/dir/deep.md", "nested/dir/deep2.txt", ".hidden-dir/inside.md", ".dotfile", "node_modules/pkg/index.js", ".git/objects/ab/cdef.md"} {
		fsWriteFile(t, filepath.Join(plain, rel), []byte("x"))
	}
	outside := filepath.Join(fsDir(t, "outside"), "target.md")
	fsWriteFile(t, outside, []byte("target"))
	if err := os.Symlink(outside, filepath.Join(plain, "linked.md")); err != nil {
		t.Fatal(err)
	}
	if err := syscall.Mkfifo(filepath.Join(plain, "pipe.fifo"), 0o644); err != nil {
		t.Fatal(err)
	}

	repo := fsDir(t, "repo")
	for rel, body := range map[string]string{".gitignore": "build/\n", "tracked.md": "x", "untracked.md": "x", "build/generated.md": "x", ".claude/notes.md": "x"} {
		fsWriteFile(t, filepath.Join(repo, rel), []byte(body))
	}
	runGit(t, repo, "init", "-b", "main")
	runGit(t, repo, "add", "tracked.md", ".claude/notes.md")
	runGit(t, repo, "commit", "-m", "seed")

	mixed := fsDir(t, "mixed")
	for _, name := range []string{"notes.txt", "aa-early.MD", "zz-late.md", "readme"} {
		fsWriteFile(t, filepath.Join(mixed, name), nil)
	}

	for _, c := range []struct {
		name       string
		root       string
		extensions []string
		want       []string
	}{
		{"a plain directory", plain, nil, []string{".dotfile", ".hidden-dir/inside.md", "nested/dir/deep.md", "nested/dir/deep2.txt", "top.md"}},
		{"a git repository", repo, []string{"md"}, []string{".claude/notes.md", "tracked.md", "untracked.md"}},
		{"extensions whatever their case and dot", mixed, []string{".MD"}, []string{"aa-early.MD", "zz-late.md"}},
	} {
		indexed := fsAskIndex(app, c.root, c.extensions...)
		if !indexed.Success || indexed.Root != c.root || indexed.Truncated || !slices.Equal(indexed.Files, c.want) {
			t.Errorf("indexing %s = success %v root %s truncated %v files %v (%s); want %v under %s",
				c.name, indexed.Success, indexed.Root, indexed.Truncated, indexed.Files, protocol.Deref(indexed.Error), c.want, c.root)
		}
	}

	missing := filepath.Join(plain, "does-not-exist")
	if refused := fsAskIndex(app, missing); refused.Success || !strings.Contains(protocol.Deref(refused.Error), missing) {
		t.Errorf("indexing a missing root = %+v (%s), want a refusal naming it", refused, protocol.Deref(refused.Error))
	}
	if refused := fsAskIndex(app, filepath.Join(plain, "top.md")); refused.Success {
		t.Errorf("indexing a file as a root = %+v, want a refusal", refused)
	}

	remote := fsRemotePeer(w)
	if refused := fsAskIndex(remote, plain); refused.Success || len(refused.Files) != 0 || !strings.Contains(protocol.Deref(refused.Error), "authenticated") {
		t.Errorf("an unauthenticated client indexed an explicit root: %v (%s)", refused.Files, protocol.Deref(refused.Error))
	}
	if omitted := fsAskIndex(remote, ""); !omitted.Success {
		t.Errorf("an unauthenticated client could not index the notebook: %s", protocol.Deref(omitted.Error))
	}
}

func TestFsIndexStopsAtItsCapAfterFilteringAndSaysItTruncated(t *testing.T) {
	const indexCap = 25000
	w := newFsWorld(t)
	app := pickerApp(w)
	root := fsDir(t, "huge")
	for i := range indexCap {
		fsWriteFile(t, filepath.Join(root, fmt.Sprintf("note%05d.md", i)), nil)
	}
	fsWriteFile(t, filepath.Join(root, "one-too-many.txt"), nil)

	if all := fsAskIndex(app, root); !all.Success || !all.Truncated || len(all.Files) != indexCap {
		t.Errorf("indexing %d files = %d files, truncated %v (%s); want the cap and a truncation", indexCap+1, len(all.Files), all.Truncated, protocol.Deref(all.Error))
	}
	if markdown := fsAskIndex(app, root, "md"); !markdown.Success || markdown.Truncated || len(markdown.Files) != indexCap {
		t.Errorf("indexing the %d markdown files = %d files, truncated %v (%s); want every one and no truncation", indexCap, len(markdown.Files), markdown.Truncated, protocol.Deref(markdown.Error))
	}
}
