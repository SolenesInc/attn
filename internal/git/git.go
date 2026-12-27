package git

import (
	"errors"
	"io/fs"
	"path/filepath"
	"slices"
)

func CanonicalizePath(path string) string {
	expanded := ExpandPath(path)
	if resolved, err := filepath.EvalSymlinks(expanded); err == nil {
		return filepath.Clean(resolved)
	} else if !errors.Is(err, fs.ErrNotExist) {
		return filepath.Clean(expanded)
	}
	cleaned := filepath.Clean(expanded)
	if cleaned != expanded {
		if resolved, err := filepath.EvalSymlinks(cleaned); err == nil {
			return filepath.Clean(resolved)
		} else if !errors.Is(err, fs.ErrNotExist) {
			return cleaned
		}
	}
	var tail []string
	cur := cleaned
	for {
		parent := filepath.Dir(cur)
		if parent == cur {
			return cleaned
		}
		tail = append(tail, filepath.Base(cur))
		cur = parent
		resolved, err := filepath.EvalSymlinks(cur)
		if err == nil {
			slices.Reverse(tail)
			return filepath.Clean(filepath.Join(append([]string{resolved}, tail...)...))
		}
		if !errors.Is(err, fs.ErrNotExist) {
			return cleaned
		}
	}
}
