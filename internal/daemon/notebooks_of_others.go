package daemon

import (
	"fmt"
	"os"
	"path"
	"path/filepath"
	"slices"
)

type notebooksOfOthers struct {
	own    string
	others []string
}

func (d *Daemon) notebooksOfOthers(profileID string) notebooksOfOthers {
	var n notebooksOfOthers
	if own, err := d.notebookRoot(profileID); err == nil {
		n.own = canonicalizeForComparison(own)
	}
	for root := range d.notebookRoots() {
		if resolved := canonicalizeForComparison(root); !pathWithin(n.own, resolved) {
			n.others = append(n.others, resolved)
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
	return !pathWithin(n.own, resolved) && slices.ContainsFunc(n.others, func(root string) bool { return pathWithin(root, resolved) })
}

func (n notebooksOfOthers) without(root string, paths []string) []string {
	return slices.DeleteFunc(slices.Clone(paths), func(rel string) bool {
		return n.hold(filepath.Join(root, filepath.FromSlash(rel)))
	})
}

func (n notebooksOfOthers) startAt(resolved string) bool {
	return slices.Contains(n.others, resolved)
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
		if info, err := os.Lstat(found.resolved); err == nil && info.Mode()&os.ModeSymlink != 0 {
			found.resolved = canonicalizeForComparison(found.resolved)
			found.held = n.holdResolved(found.resolved)
		} else {
			found.held = found.resolved != n.own && (parent.held || n.startAt(found.resolved))
		}
		known[relDir] = found
		return found
	}
	return func(relDir string) bool { return find(relDir).held }
}
