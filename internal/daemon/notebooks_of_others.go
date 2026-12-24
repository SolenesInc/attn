package daemon

import (
	"fmt"
	"iter"
	"os"
	"path"
	"path/filepath"
	"slices"
)

type folderOnDisk struct {
	path string
	info os.FileInfo
}

func folderOnDiskAt(root string) folderOnDisk {
	resolved := canonicalizeForComparison(root)
	info, _ := os.Stat(resolved)
	return folderOnDisk{path: resolved, info: info}
}

func (f folderOnDisk) is(resolved string, info os.FileInfo) bool {
	return f.path == resolved || (f.info != nil && info != nil && os.SameFile(f.info, info))
}

func foldersUpFrom(path string) iter.Seq2[string, os.FileInfo] {
	return func(yield func(string, os.FileInfo) bool) {
		for folder := path; ; folder = filepath.Dir(folder) {
			info, _ := os.Stat(folder)
			if !yield(folder, info) || folder == filepath.Dir(folder) {
				return
			}
		}
	}
}

func (f folderOnDisk) holds(path string) bool {
	for folder, info := range foldersUpFrom(path) {
		if f.is(folder, info) {
			return true
		}
	}
	return false
}

type notebooksOfOthers struct {
	own    folderOnDisk
	others []folderOnDisk
}

func (d *Daemon) notebooksOfOthers(profileID string) notebooksOfOthers {
	var n notebooksOfOthers
	if own, err := d.notebookRoot(profileID); err == nil {
		n.own = folderOnDiskAt(own)
	}
	for root := range d.notebookRoots() {
		if folder := folderOnDiskAt(root); !n.own.is(folder.path, folder.info) {
			n.others = append(n.others, folder)
		}
	}
	return n
}

func (d *Daemon) refuseOtherProfilesNotebook(profileID, path string) error {
	return d.notebooksOfOthers(profileID).refuse(path)
}

func (n notebooksOfOthers) refuse(path string) error {
	if n.hold(path) {
		return fmt.Errorf("%s is in another profile's Notebook", path)
	}
	return nil
}

func (n notebooksOfOthers) hold(path string) bool {
	return len(n.others) > 0 && n.holdResolved(canonicalizeForComparison(path))
}

func (n notebooksOfOthers) holdResolved(resolved string) bool {
	for folder, info := range foldersUpFrom(resolved) {
		if n.own.is(folder, info) {
			return false
		}
		if n.startAt(folder, info) {
			return true
		}
	}
	return false
}

func (n notebooksOfOthers) without(root string, paths []string) []string {
	return slices.DeleteFunc(slices.Clone(paths), func(rel string) bool {
		return n.hold(filepath.Join(root, filepath.FromSlash(rel)))
	})
}

func (n notebooksOfOthers) startAt(resolved string, info os.FileInfo) bool {
	return slices.ContainsFunc(n.others, func(other folderOnDisk) bool { return other.is(resolved, info) })
}

func (n notebooksOfOthers) foldersHeldUnder(root string) func(relDir string) bool {
	if len(n.others) == 0 {
		return func(string) bool { return false }
	}
	type folder struct {
		resolved string
		held     bool
	}
	top := canonicalizeForComparison(root)
	known := map[string]folder{".": {resolved: top, held: n.holdResolved(top)}}
	var find func(relDir string) folder
	find = func(relDir string) folder {
		if found, seen := known[relDir]; seen {
			return found
		}
		parent := find(path.Dir(relDir))
		found := folder{resolved: parent.resolved + string(filepath.Separator) + path.Base(relDir)}
		info, _ := os.Lstat(found.resolved)
		if info != nil && info.Mode()&os.ModeSymlink != 0 {
			found.resolved = canonicalizeForComparison(found.resolved)
			found.held = n.holdResolved(found.resolved)
		} else {
			found.held = !n.own.is(found.resolved, info) && (parent.held || n.startAt(found.resolved, info))
		}
		known[relDir] = found
		return found
	}
	return func(relDir string) bool { return find(relDir).held }
}
