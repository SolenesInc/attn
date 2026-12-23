package fsdoc

import (
	"fmt"
	"os"
	"path"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/notebook"
)

// MaxFileSize is past every source written by hand: of 98,244 text and code files in 2026-12's
// checkouts the largest such file is 1.66 MB, and the 14 over 2 MiB are generated or bundled.
const MaxFileSize = 2 << 20

type Store struct {
	root     string
	dotPaths bool
	refuse   func(abs string) error
	mu       *sync.Mutex
}

func NewStore(root string) *Store {
	if root != "" {
		root = filepath.Clean(root)
	}
	return &Store{root: root, mu: &sync.Mutex{}}
}

func (s *Store) WithDotPaths() *Store {
	with := *s
	with.dotPaths = true
	return &with
}

func (s *Store) Refusing(refuse func(abs string) error) *Store {
	with := *s
	with.refuse = refuse
	return &with
}

func (s *Store) Root() string { return s.root }

type Entry struct {
	Path     string
	Name     string
	IsDir    bool
	Size     int64
	Modified string
}

type Conflict struct {
	CurrentHash string
}

func (s *Store) List(dir string) ([]Entry, error) {
	rel, err := s.cleanRel(dir, true)
	if err != nil {
		return nil, err
	}
	abs, err := s.abs(rel)
	if err != nil {
		return nil, err
	}
	info, statErr := os.Stat(abs)
	if statErr != nil {
		if os.IsNotExist(statErr) {
			if rel == "" {
				return []Entry{}, nil
			}
			return nil, fmt.Errorf("fsdoc: %s not found", dir)
		}
		return nil, statErr
	}
	if !info.IsDir() {
		return nil, fmt.Errorf("fsdoc: %q is not a directory", dir)
	}
	dirents, err := os.ReadDir(abs)
	if err != nil {
		return nil, err
	}
	var entries []Entry
	for _, dirent := range dirents {
		name := dirent.Name()
		if strings.HasPrefix(name, ".") {
			continue
		}
		childAbs := filepath.Join(abs, name)
		if s.refused(childAbs) != nil || notebook.EnsureWithinResolvedRoot(s.root, childAbs) != nil {
			continue
		}
		childInfo, ierr := dirent.Info()
		if ierr != nil {
			continue
		}
		childRel := name
		if rel != "" {
			childRel = rel + "/" + name
		}
		e := Entry{Path: childRel, Name: name, IsDir: childInfo.IsDir()}
		if !childInfo.IsDir() {
			e.Size = childInfo.Size()
			e.Modified = childInfo.ModTime().UTC().Format(time.RFC3339)
		}
		entries = append(entries, e)
	}
	sort.Slice(entries, func(i, j int) bool {
		if entries[i].IsDir != entries[j].IsDir {
			return entries[i].IsDir
		}
		return entries[i].Name < entries[j].Name
	})
	return entries, nil
}

func (s *Store) Read(p string) (content []byte, hash string, err error) {
	return s.ReadWithLimit(p, MaxFileSize)
}

func (s *Store) Path(p string) (abs string, err error) {
	rel, err := s.cleanRel(p, false)
	if err != nil {
		return "", err
	}
	return s.abs(rel)
}

func (s *Store) File(p string) (abs string, info os.FileInfo, err error) {
	abs, err = s.Path(p)
	if err != nil {
		return "", nil, err
	}
	info, err = os.Lstat(abs)
	if os.IsNotExist(err) {
		return "", nil, fmt.Errorf("fsdoc: %s not found", p)
	}
	if err != nil {
		return "", nil, err
	}
	if !info.Mode().IsRegular() {
		return "", nil, fmt.Errorf("fsdoc: %q is not a regular file", p)
	}
	return abs, info, nil
}

func (s *Store) ReadWithLimit(p string, maxBytes int64) (content []byte, hash string, err error) {
	abs, info, err := s.File(p)
	if err != nil {
		return nil, "", err
	}
	if info.Size() > maxBytes {
		return nil, "", fmt.Errorf("fsdoc: %q exceeds %d byte read cap", p, maxBytes)
	}
	content, err = os.ReadFile(abs)
	if err != nil {
		if os.IsNotExist(err) {
			return nil, "", fmt.Errorf("fsdoc: %s not found", p)
		}
		return nil, "", err
	}
	return content, notebook.Hash(content), nil
}

func (s *Store) Write(p string, content []byte, baseHash string) (newHash string, conflict *Conflict, err error) {
	rel, err := s.cleanRel(p, false)
	if err != nil {
		return "", nil, err
	}
	abs, err := s.abs(rel)
	if err != nil {
		return "", nil, err
	}
	if int64(len(content)) > MaxFileSize {
		return "", nil, fmt.Errorf("fsdoc: content for %q exceeds %d bytes", p, MaxFileSize)
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	info, lstatErr := os.Lstat(abs)
	if lstatErr != nil && !os.IsNotExist(lstatErr) {
		return "", nil, lstatErr
	}
	if lstatErr == nil && !info.Mode().IsRegular() {
		return "", nil, fmt.Errorf("fsdoc: %q is not a regular file", p)
	}
	existing, statErr := os.ReadFile(abs)
	exists := statErr == nil
	if statErr != nil && !os.IsNotExist(statErr) {
		return "", nil, statErr
	}
	if baseHash == "" {
		if exists {
			return "", &Conflict{CurrentHash: notebook.Hash(existing)}, nil
		}
	} else {
		if !exists {
			return "", &Conflict{CurrentHash: ""}, nil
		}
		if cur := notebook.Hash(existing); cur != baseHash {
			return "", &Conflict{CurrentHash: cur}, nil
		}
	}
	if err := writeAtomic(abs, content); err != nil {
		return "", nil, err
	}
	return notebook.Hash(content), nil, nil
}

func (s *Store) Exists(p string) (bool, error) {
	rel, err := s.cleanRel(p, false)
	if err != nil {
		return false, err
	}
	if s.refused(s.joined(rel)) != nil {
		return false, nil
	}
	abs, err := s.abs(rel)
	if err != nil {
		return false, err
	}
	if _, err := os.Stat(abs); err != nil {
		if os.IsNotExist(err) {
			return false, nil
		}
		return false, err
	}
	return true, nil
}

func CleanPath(p string) (string, error) { return cleanRel(p, false, false) }

func (s *Store) cleanRel(p string, allowRoot bool) (string, error) {
	return cleanRel(p, allowRoot, s.dotPaths)
}

func cleanRel(p string, allowRoot, dotPaths bool) (string, error) {
	trimmed := strings.TrimSpace(p)
	rel := strings.TrimPrefix(path.Clean("/"+strings.TrimPrefix(trimmed, "/")), "/")
	if rel == "" || rel == "." {
		if allowRoot {
			return "", nil
		}
		return "", fmt.Errorf("fsdoc: %q is the root, not a file", p)
	}
	for seg := range strings.SplitSeq(rel, "/") {
		if seg == "" {
			return "", fmt.Errorf("fsdoc: %q has an empty path segment", p)
		}
		if !dotPaths && strings.HasPrefix(seg, ".") {
			return "", fmt.Errorf("fsdoc: %q has a dotfile/dotdir segment", p)
		}
	}
	return rel, nil
}

func (s *Store) joined(rel string) string {
	return filepath.Join(s.root, filepath.FromSlash(rel))
}

func (s *Store) refused(abs string) error {
	if s.refuse == nil {
		return nil
	}
	return s.refuse(abs)
}

func (s *Store) abs(rel string) (string, error) {
	abs := s.joined(rel)
	if abs != s.root && !strings.HasPrefix(abs, s.root+string(filepath.Separator)) {
		return "", fmt.Errorf("fsdoc: %q escapes the root", rel)
	}
	if err := s.refused(abs); err != nil {
		return "", err
	}
	if err := notebook.EnsureWithinResolvedRoot(s.root, abs); err != nil {
		return "", err
	}
	return abs, nil
}

func writeAtomic(absPath string, content []byte) error {
	if err := os.MkdirAll(filepath.Dir(absPath), 0o755); err != nil {
		return err
	}
	mode := os.FileMode(0o644)
	if info, err := os.Stat(absPath); err == nil {
		mode = info.Mode().Perm()
	}
	tmp := filepath.Join(filepath.Dir(absPath), fmt.Sprintf(".%s.tmp.%d.%d", filepath.Base(absPath), os.Getpid(), time.Now().UnixNano()))
	if err := os.WriteFile(tmp, content, mode); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	if err := os.Chmod(tmp, mode); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	if err := os.Rename(tmp, absPath); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	return nil
}
