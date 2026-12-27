package notebook

import (
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
)

func skipUnreadableBelow(root, path string, dirent fs.DirEntry, err error) error {
	if !os.IsPermission(err) || path == root {
		return err
	}
	if dirent != nil && dirent.IsDir() {
		return fs.SkipDir
	}
	return nil
}

func EnsureWithinResolvedRoot(root, abs string) error {
	realRoot, err := filepath.EvalSymlinks(root)
	if err != nil {
		if os.IsNotExist(err) {
			return nil
		}
		return err
	}
	probe := abs
	for {
		resolved, err := filepath.EvalSymlinks(probe)
		if err == nil {
			if resolved != realRoot && !strings.HasPrefix(resolved, realRoot+string(filepath.Separator)) {
				return fmt.Errorf("notebook: %q resolves outside the notebook root via a symlink", abs)
			}
			return nil
		}
		if !os.IsNotExist(err) {
			return err
		}
		parent := filepath.Dir(probe)
		if parent == probe {
			return nil
		}
		probe = parent
	}
}
