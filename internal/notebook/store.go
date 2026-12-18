package notebook

import (
	"fmt"
	"io"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/attndoc"
)

type Store struct {
	root string
	mu   sync.Mutex
}

func NewStore(root string) *Store {
	if root != "" {
		root = filepath.Clean(root)
	}
	return &Store{root: root}
}

func (s *Store) Root() string { return s.root }

func (s *Store) EnsureScaffold() (created []SelfWrite, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if _, statErr := os.Stat(s.root); statErr != nil && !os.IsNotExist(statErr) {
		return nil, statErr
	}
	if err := os.MkdirAll(s.root, 0o755); err != nil {
		return nil, fmt.Errorf("create notebook root: %w", err)
	}
	for _, dir := range scaffoldDirs() {
		abs := filepath.Join(s.root, filepath.FromSlash(dir))
		if err := s.checkWithinResolvedRoot(abs); err != nil {
			return nil, err
		}
		if err := os.MkdirAll(abs, 0o755); err != nil {
			return nil, err
		}
	}
	for _, f := range scaffoldFiles() {
		abs := filepath.Join(s.root, filepath.FromSlash(f.relPath))
		if err := s.checkWithinResolvedRoot(abs); err != nil {
			return created, err
		}
		if _, statErr := os.Stat(abs); statErr == nil {
			continue
		} else if !os.IsNotExist(statErr) {
			return created, statErr
		}
		if err := writeAtomic(abs, []byte(f.content)); err != nil {
			return created, err
		}
		created = append(created, SelfWrite{Rel: f.relPath, Hash: Hash([]byte(f.content))})
	}
	return created, nil
}

var journalDateRE = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^\d{4}-\d{2}-\d{2}$`)
})

func (s *Store) AppendJournal(dateISO, entry string) (relPath string, hash string, err error) {
	rel, err := JournalPath(dateISO)
	if err != nil {
		return "", "", err
	}
	abs, err := s.abs(rel)
	if err != nil {
		return "", "", err
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	existing, statErr := os.ReadFile(abs)
	if statErr != nil && !os.IsNotExist(statErr) {
		return "", "", statErr
	}
	out, err := AppendedJournal(existing, statErr == nil, dateISO, entry)
	if err != nil {
		return "", "", err
	}
	if err := writeAtomic(abs, out); err != nil {
		return "", "", err
	}
	return rel, Hash(out), nil
}

func JournalPath(dateISO string) (string, error) {
	if !journalDateRE().MatchString(dateISO) {
		return "", fmt.Errorf("notebook: invalid journal date %q (want YYYY-MM-DD)", dateISO)
	}
	return path.Join(DirJournal, dateISO+".md"), nil
}

func AppendedJournal(existing []byte, exists bool, dateISO, entry string) ([]byte, error) {
	if strings.TrimSpace(entry) == "" {
		return nil, fmt.Errorf("notebook: empty journal entry")
	}
	doc := Document{Frontmatter: map[string]any{"type": TypeJournal}, Body: "# " + dateISO + "\n"}
	if exists {
		doc = ParsePermissive(existing)
	}
	doc.Body = strings.TrimRight(doc.Body, "\n") + "\n\n" + strings.TrimRight(entry, "\n") + "\n"
	out := doc.Bytes()
	if int64(len(out)) > MaxFileSize {
		return nil, fmt.Errorf("notebook: %s exceeds %d bytes", path.Join(DirJournal, dateISO+".md"), MaxFileSize)
	}
	return out, nil
}

const listFrontmatterScanLimit = 64 << 10

func skipUnreadableBelow(root, path string, dirent fs.DirEntry, err error) error {
	if !os.IsPermission(err) || path == root {
		return err
	}
	if dirent != nil && dirent.IsDir() {
		return fs.SkipDir
	}
	return nil
}

func (s *Store) notes() ([]Entry, error) {
	var entries []Entry
	walkRoot := s.root
	if resolved, err := filepath.EvalSymlinks(s.root); err == nil {
		walkRoot = resolved
	}
	walkErr := filepath.WalkDir(walkRoot, func(p string, dirent fs.DirEntry, err error) error {
		if err != nil {
			if os.IsNotExist(err) {
				if p == walkRoot {
					return fs.SkipAll
				}
				return nil
			}
			return skipUnreadableBelow(walkRoot, p, dirent, err)
		}
		if dirent.IsDir() {
			if p != walkRoot && strings.HasPrefix(dirent.Name(), ".") {
				return fs.SkipDir
			}
			return nil
		}
		name := dirent.Name()
		if strings.HasPrefix(name, ".") || !IsNoteExt(name) {
			return nil
		}
		relAbs, rerr := filepath.Rel(walkRoot, p)
		if rerr != nil {
			return nil
		}
		rel := filepath.ToSlash(relAbs)
		info, ierr := dirent.Info()
		if ierr != nil {
			return nil
		}
		if err := s.checkWithinResolvedRoot(p); err != nil {
			return nil
		}
		if attndoc.IsAttnDocPath(name) {
			title := ""
			if info.Size() <= MaxFileSize {
				if raw, rerr := os.ReadFile(p); rerr == nil {
					if parsed := attndoc.ParseTolerant(raw); !parsed.RawFallback {
						title = attndoc.Title(parsed.Doc)
					}
				}
			}
			entries = append(entries, Entry{
				Path:    rel,
				Type:    "attndoc",
				Title:   title,
				Updated: info.ModTime().UTC().Format(time.RFC3339),
				Size:    info.Size(),
			})
			return nil
		}
		raw, rerr := readPrefix(p, listFrontmatterScanLimit)
		if rerr != nil {
			return nil
		}
		doc := ParsePermissive(raw)
		updated := doc.Updated()
		if updated == "" {
			updated = info.ModTime().UTC().Format(time.RFC3339)
		}
		entries = append(entries, Entry{
			Path:    rel,
			Type:    doc.Type(),
			Title:   doc.Title(),
			Summary: doc.Summary(),
			Updated: updated,
			Size:    info.Size(),
		})
		return nil
	})
	if walkErr != nil {
		return nil, walkErr
	}
	sort.Slice(entries, func(i, j int) bool { return entries[i].Path < entries[j].Path })
	return entries, nil
}

func (s *Store) Backlinks(target string) ([]Entry, error) {
	want, err := CleanPath(target)
	if err != nil {
		return nil, err
	}
	entries, err := s.notes()
	if err != nil {
		return nil, err
	}
	var out []Entry
	for _, e := range entries {
		if e.Path == want {
			continue
		}
		if e.Size > MaxFileSize {
			continue
		}
		abs, aerr := s.abs(e.Path)
		if aerr != nil {
			continue
		}
		content, rerr := os.ReadFile(abs)
		if rerr != nil {
			continue
		}
		if attndoc.IsAttnDocPath(e.Path) {
			if parsed := attndoc.ParseTolerant(content); !parsed.RawFallback && linksMatchTarget(attndoc.DocLinks(parsed.Doc), want) {
				out = append(out, e)
			}
			continue
		}
		if bodyLinksTo(ParsePermissive(content).Body, want) {
			out = append(out, e)
		}
	}
	return out, nil
}

func bodyLinksTo(body, want string) bool {
	return linksMatchTarget(Links(body), want)
}

func linksMatchTarget(links []string, want string) bool {
	for _, link := range links {
		p := link
		if i := strings.IndexByte(p, '#'); i >= 0 {
			p = p[:i]
		}
		cleaned, err := CleanPath(p)
		if err != nil {
			continue
		}
		if cleaned == want {
			return true
		}
	}
	return false
}

func (s *Store) abs(p string) (string, error) {
	rel, err := CleanPath(p)
	if err != nil {
		return "", err
	}
	abs := filepath.Join(s.root, filepath.FromSlash(rel))
	if abs != s.root && !strings.HasPrefix(abs, s.root+string(filepath.Separator)) {
		return "", fmt.Errorf("notebook: %q escapes the notebook root", p)
	}
	if err := s.checkWithinResolvedRoot(abs); err != nil {
		return "", err
	}
	return abs, nil
}

func (s *Store) checkWithinResolvedRoot(abs string) error {
	return EnsureWithinResolvedRoot(s.root, abs)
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

func readPrefix(path string, limit int64) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	return io.ReadAll(io.LimitReader(f, limit))
}

func writeAtomic(absPath string, content []byte) error {
	if err := os.MkdirAll(filepath.Dir(absPath), 0o755); err != nil {
		return err
	}
	tmp := filepath.Join(filepath.Dir(absPath), fmt.Sprintf(".%s.tmp.%d.%d", filepath.Base(absPath), os.Getpid(), time.Now().UnixNano()))
	if err := os.WriteFile(tmp, content, 0o644); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	if err := os.Rename(tmp, absPath); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	return nil
}
