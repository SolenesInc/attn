package modules

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
)

// PartOfModule says whether a path in a module's folder belongs to the module. A name that starts
// with a dot does not, .luaurc aside, nor does a copy an editor leaves: notes~ or #notes#.
func PartOfModule(name string) bool {
	for part := range strings.SplitSeq(name, "/") {
		switch {
		case part == ".luaurc":
		case strings.HasPrefix(part, "."), strings.HasSuffix(part, "~"):
			return false
		case strings.HasPrefix(part, "#") && strings.HasSuffix(part, "#"):
			return false
		}
	}
	return true
}

// WatchedPath is a path in a module's folder whose change is a change of the module, "." being the
// folder itself.
func WatchedPath(name string) (string, error) {
	if name != "." && !PartOfModule(name) {
		return "", fs.ErrInvalid
	}
	return name, nil
}

// contents is a module's files with the ones that may be executed.
type contents struct {
	Files       Files
	Executables map[string]bool
}

func (c contents) clone() contents {
	files := make(Files, len(c.Files))
	for name, content := range c.Files {
		files[name] = bytes.Clone(content)
	}
	return contents{Files: files, Executables: maps.Clone(c.Executables)}
}

func (c contents) hash() string {
	sum := sha256.New()
	for _, name := range slices.Sorted(maps.Keys(c.Files)) {
		fmt.Fprintf(sum, "%d:%s %t %d:", len(name), name, c.Executables[name], len(c.Files[name]))
		sum.Write(c.Files[name])
	}
	return hex.EncodeToString(sum.Sum(nil))
}

var shippedBuiltIns = sync.OnceValue(func() map[string]shippedModule {
	shipped := map[string]shippedModule{}
	for _, name := range BuiltIns() {
		files, _ := Shipped(name)
		built := contents{Files: files}
		shipped[name] = shippedModule{contents: built, hash: built.hash()}
	}
	return shipped
})

func isFolder(path string) bool {
	info, err := os.Stat(path)
	return err == nil && info.IsDir()
}

// readFolder reads every file of a module's folder, or refuses it with each file it cannot take.
func readFolder(dir string) (contents, error) { return readFolderWithin(dir, math.MaxInt64) }

// readFolderWithin refuses a folder whose files hold more than limit bytes, and reads none past it.
func readFolderWithin(dir string, limit int64) (contents, error) {
	read := contents{Files: Files{}, Executables: map[string]bool{}}
	size := int64(0)
	var problems []Problem
	err := filepath.WalkDir(dir, func(at string, entry fs.DirEntry, err error) error {
		rel, relErr := filepath.Rel(dir, at)
		if relErr != nil {
			return relErr
		}
		name := filepath.ToSlash(rel)
		if at != dir && !PartOfModule(name) {
			if entry.IsDir() {
				return filepath.SkipDir
			}
			return nil
		}
		unreadable := func(err error) error {
			var at *fs.PathError
			switch {
			case errors.Is(err, fs.ErrNotExist):
				return nil
			case errors.As(err, &at):
				err = at.Err
			}
			problems = append(problems, Problem{File: name, Text: "attn cannot read it: " + err.Error()})
			return nil
		}
		if err != nil {
			if at == dir {
				return err
			}
			return unreadable(err)
		}
		if entry.IsDir() {
			return nil
		}
		if !entry.Type().IsRegular() {
			problems = append(problems, Problem{File: name, Text: "it is not a regular file: a module's folder holds files and folders only"})
			return nil
		}
		info, err := entry.Info()
		if err != nil {
			return unreadable(err)
		}
		if size += info.Size(); size > limit {
			return nil
		}
		content, err := os.ReadFile(at)
		if err != nil {
			return unreadable(err)
		}
		read.Files[name] = content
		if info.Mode().Perm()&0o111 != 0 {
			read.Executables[name] = true
		}
		return nil
	})
	if err != nil {
		return contents{}, err
	}
	if len(problems) > 0 {
		return contents{}, refusedFor(CodeBadFolder, "", "; ", problems)
	}
	if size > limit {
		return contents{}, tooLarge(size, limit)
	}
	return read, nil
}

// writeFolder makes a folder that holds the module files held hold the files with instead. It leaves
// what is no part of the module, and removes a subfolder it empties.
func writeFolder(dir string, held, with contents) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	for name := range held.Files {
		if with.Files.Has(name) {
			continue
		}
		gone := filepath.Join(dir, filepath.FromSlash(name))
		if err := os.Remove(gone); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		for parent := filepath.Dir(gone); parent != dir && os.Remove(parent) == nil; {
			parent = filepath.Dir(parent)
		}
	}
	for _, name := range slices.Sorted(maps.Keys(with.Files)) {
		target := filepath.Join(dir, filepath.FromSlash(name))
		mode := os.FileMode(0o644)
		if with.Executables[name] {
			mode = 0o755
		}
		if before, ok := held.Files[name]; !ok || !bytes.Equal(before, with.Files[name]) {
			if err := os.MkdirAll(filepath.Dir(target), 0o755); err != nil {
				return err
			}
			if err := os.Remove(target); err != nil && !errors.Is(err, fs.ErrNotExist) {
				return err
			}
			if err := os.WriteFile(target, with.Files[name], mode); err != nil {
				return err
			}
		} else if held.Executables[name] != with.Executables[name] {
			if err := os.Chmod(target, mode); err != nil {
				return err
			}
		}
	}
	return nil
}

// leftInFolders is what stays in the folders a write replaces with files: what is no part of the
// module, and empty folders.
func leftInFolders(dir string, held, with contents) ([]string, error) {
	var left []string
	for _, name := range slices.Sorted(maps.Keys(with.Files)) {
		target := filepath.Join(dir, filepath.FromSlash(name))
		if !isFolder(target) {
			continue
		}
		err := filepath.WalkDir(target, func(at string, entry fs.DirEntry, err error) error {
			if err != nil || at == target {
				return err
			}
			rel, err := filepath.Rel(dir, at)
			if err != nil {
				return err
			}
			found := filepath.ToSlash(rel)
			if held.Files.Has(found) || entry.IsDir() && PartOfModule(found) && held.anyUnder(found) {
				return nil
			}
			left = append(left, found)
			if entry.IsDir() {
				return filepath.SkipDir
			}
			return nil
		})
		if err != nil {
			return nil, err
		}
	}
	return left, nil
}

func (c contents) anyUnder(folder string) bool {
	for name := range c.Files {
		if strings.HasPrefix(name, folder+"/") {
			return true
		}
	}
	return false
}

// holdsOthers says whether a folder holds something that is no part of a module, at any depth.
func holdsOthers(dir string) bool {
	found := errors.New("found")
	err := filepath.WalkDir(dir, func(at string, _ fs.DirEntry, err error) error {
		if err == nil && at != dir && !PartOfModule(filepath.Base(at)) {
			return found
		}
		return nil
	})
	return errors.Is(err, found)
}
