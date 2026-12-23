package files

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
)

// The 619 videos in one profile's seeds hold 1.6 GB together, and the largest holds 84.8 MB (2026-12-23).
const CacheLimit = 2 << 30

// The user chose 7 days (ask a-8qvc6n).
const CacheKept = 7 * 24 * time.Hour

// Three times the largest of those 619 videos (2026-12-23).
const KeptCopyLimit = 256 << 20

// FolderName and HeldName are where a machine's data folder keeps brought files, and the app names
// a file sent to an agent by them.
const (
	FolderName = "file-cache"
	HeldName   = "files"
)

// Key names a file in the cache. A kept copy has an Owner, the ask or chat that links it. A file brought
// for a program has none.
type Key struct {
	Profile string `json:"profile"`
	Owner   string `json:"owner,omitempty"`
	Machine string `json:"machine"`
	Path    string `json:"path"`
	Version string `json:"version"`
}

type Cache struct {
	Folder string
	Limit  int64
	Now    func() time.Time
	// Lasts says whether the copies of an owner stay however long nobody uses them.
	Lasts func(owner string) (bool, error)

	mu sync.Mutex
}

// Kept is the copy of a linked file that the cache holds for the link's owner.
type Kept struct {
	Key  Key       `json:"key"`
	Name string    `json:"name"`
	Made time.Time `json:"made"`
	Path string    `json:"-"`
}

func (c *Cache) Put(ctx context.Context, key Key, file File) (string, error) {
	info := file.Info()
	if !filepath.IsLocal(info.Name) || info.Name == "." || filepath.Base(info.Name) != info.Name {
		return "", fmt.Errorf("%q is not a file's name", info.Name)
	}
	if info.Bytes > c.Limit {
		return "", fmt.Errorf("%s is larger than %d GiB, the most attn brings to a machine", info.Name, c.Limit>>30)
	}
	folder, err := c.folderOf(key)
	if err != nil {
		return "", err
	}
	path := filepath.Join(folder, info.Name)
	if held, err := c.use(path, info.Bytes); held || err != nil {
		return path, err
	}
	staged, err := c.stage(ctx, file)
	if err != nil {
		return "", err
	}
	defer os.RemoveAll(staged)
	pausepoint.At(pausepoint.FileStaged)
	return path, c.keep(ctx, staged, path, info.Bytes)
}

// Keep holds a copy of file for key.Owner in place of the copy of an earlier version.
func (c *Cache) Keep(ctx context.Context, key Key, file File) error {
	info := file.Info()
	if info.Bytes > KeptCopyLimit {
		return fmt.Errorf("%s is larger than %d MiB, the most attn keeps a copy of", info.Name, KeptCopyLimit>>20)
	}
	if _, err := c.Put(ctx, key, file); err != nil {
		return err
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	earlier, held, err := c.readKept(key)
	if err != nil || held && earlier.Key == key {
		return err
	}
	if err := c.writeKept(Kept{Key: key, Name: info.Name, Made: c.Now()}); err != nil || !held {
		return err
	}
	return os.RemoveAll(filepath.Dir(earlier.Path))
}

// Kept finds the copy of the file at key's path, of whichever version, and counts as a use of it.
func (c *Cache) Kept(key Key) (Kept, bool, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	kept, held, err := c.readKept(key)
	if err != nil || !held {
		return Kept{}, false, err
	}
	return kept, true, c.usedNow(filepath.Dir(kept.Path))
}

func (c *Cache) Recover() error {
	return errors.Join(os.RemoveAll(c.staging()), c.Prune())
}

func (c *Cache) Prune() error {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.trimTo(c.Limit)
}

func (c *Cache) Forget(profiles ...string) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	var failed error
	for _, profile := range profiles {
		failed = errors.Join(failed, os.RemoveAll(filepath.Join(c.held(), profile)))
	}
	return errors.Join(failed, c.dropKeptWithoutFile())
}

func (c *Cache) BelongTo(home string) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	marker := filepath.Join(c.Folder, "home")
	owner, err := os.ReadFile(marker)
	if err == nil && string(owner) == home {
		return nil
	}
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if err := errors.Join(os.RemoveAll(c.held()), os.RemoveAll(c.index())); err != nil {
		return err
	}
	if err := os.MkdirAll(c.Folder, 0o700); err != nil {
		return err
	}
	return os.WriteFile(marker, []byte(home), 0o600)
}

func (c *Cache) Holds(path string) bool {
	inside, err := isInside(filepath.Dir(path), c.Folder)
	return err == nil && inside
}

// BroughtFor says whether folder is the one a file brought for profile is in.
func (c *Cache) BroughtFor(profile, folder string) bool {
	return profile != "" && filepath.Dir(filepath.Clean(folder)) == filepath.Join(c.held(), profile)
}

func (c *Cache) held() string { return filepath.Join(c.Folder, HeldName) }

func (c *Cache) staging() string { return filepath.Join(c.Folder, "staging") }

func (c *Cache) index() string { return filepath.Join(c.Folder, "kept") }

func (c *Cache) folderOf(key Key) (string, error) {
	named, err := hashOf(key)
	return filepath.Join(c.held(), key.Profile, named), err
}

func hashOf(key Key) (string, error) {
	named, err := json.Marshal(key)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(named)
	return hex.EncodeToString(sum[:]), nil
}

func (c *Cache) rowOf(key Key) (string, error) {
	key.Version = ""
	named, err := hashOf(key)
	return filepath.Join(c.index(), named), err
}

func (c *Cache) readKept(key Key) (Kept, bool, error) {
	row, err := c.rowOf(key)
	if err != nil {
		return Kept{}, false, err
	}
	return c.readRow(row)
}

func (c *Cache) readRow(row string) (Kept, bool, error) {
	written, err := os.ReadFile(row)
	if errors.Is(err, os.ErrNotExist) {
		return Kept{}, false, nil
	}
	if err != nil {
		return Kept{}, false, err
	}
	var kept Kept
	if json.Unmarshal(written, &kept) != nil {
		return Kept{}, false, nil
	}
	folder, err := c.folderOf(kept.Key)
	if err != nil {
		return Kept{}, false, err
	}
	kept.Path = filepath.Join(folder, kept.Name)
	if _, err := os.Lstat(kept.Path); errors.Is(err, os.ErrNotExist) {
		return Kept{}, false, nil
	} else if err != nil {
		return Kept{}, false, err
	}
	return kept, true, nil
}

func (c *Cache) writeKept(kept Kept) error {
	row, err := c.rowOf(kept.Key)
	if err != nil {
		return err
	}
	written, err := json.Marshal(kept)
	if err != nil {
		return err
	}
	if err := errors.Join(os.MkdirAll(c.staging(), 0o700), os.MkdirAll(c.index(), 0o700)); err != nil {
		return err
	}
	staged, err := os.CreateTemp(c.staging(), "")
	if err != nil {
		return err
	}
	defer os.Remove(staged.Name())
	_, err = staged.Write(written)
	if err := errors.Join(err, staged.Close()); err != nil {
		return err
	}
	return os.Rename(staged.Name(), row)
}

func (c *Cache) rows() ([]string, error) {
	entries, err := os.ReadDir(c.index())
	if errors.Is(err, os.ErrNotExist) {
		return nil, nil
	}
	rows := make([]string, len(entries))
	for i, entry := range entries {
		rows[i] = filepath.Join(c.index(), entry.Name())
	}
	return rows, err
}

func (c *Cache) dropKeptWithoutFile() error {
	rows, err := c.rows()
	if err != nil {
		return err
	}
	for _, row := range rows {
		_, held, err := c.readRow(row)
		if err == nil && !held {
			err = os.Remove(row)
		}
		if err != nil {
			return err
		}
	}
	return nil
}

func (c *Cache) lasting() (map[string]bool, error) {
	rows, err := c.rows()
	if err != nil {
		return nil, err
	}
	folders, asked := map[string]bool{}, map[string]bool{}
	for _, row := range rows {
		kept, held, err := c.readRow(row)
		if err != nil {
			return nil, err
		}
		if !held {
			continue
		}
		lasts, known := asked[kept.Key.Owner]
		if !known {
			if lasts, err = c.Lasts(kept.Key.Owner); err != nil {
				return nil, err
			}
			asked[kept.Key.Owner] = lasts
		}
		if lasts {
			folders[filepath.Dir(kept.Path)] = true
		}
	}
	return folders, nil
}

func (c *Cache) use(path string, bytes int64) (bool, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.useHeld(path, bytes)
}

func (c *Cache) useHeld(path string, bytes int64) (bool, error) {
	stat, err := os.Lstat(path)
	if errors.Is(err, os.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	if !stat.Mode().IsRegular() || stat.Size() != bytes {
		return false, nil
	}
	return true, c.usedNow(filepath.Dir(path))
}

func (c *Cache) usedNow(folder string) error {
	now := c.Now()
	return os.Chtimes(folder, now, now)
}

func (c *Cache) stage(ctx context.Context, file File) (string, error) {
	if err := os.MkdirAll(c.staging(), 0o700); err != nil {
		return "", err
	}
	folder, err := os.MkdirTemp(c.staging(), "")
	if err != nil {
		return "", err
	}
	if err := copyInto(ctx, filepath.Join(folder, file.Info().Name), file); err != nil {
		return "", errors.Join(err, os.RemoveAll(folder))
	}
	return folder, nil
}

func copyInto(ctx context.Context, path string, file File) error {
	content, err := file.Read(ctx, 0, file.Info().Bytes)
	if err != nil {
		return err
	}
	defer content.Close()
	staged, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o400)
	if err != nil {
		return err
	}
	_, err = io.Copy(staged, content)
	if err == nil {
		err = staged.Sync()
	}
	return errors.Join(err, staged.Close())
}

func (c *Cache) keep(ctx context.Context, staged, path string, bytes int64) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if err := ctx.Err(); err != nil {
		return err
	}
	if held, err := c.useHeld(path, bytes); held || err != nil {
		return err
	}
	if err := c.trimTo(c.Limit - bytes); err != nil {
		return err
	}
	folder := filepath.Dir(path)
	if err := os.MkdirAll(filepath.Dir(folder), 0o700); err != nil {
		return err
	}
	if err := os.RemoveAll(folder); err != nil {
		return err
	}
	if err := os.Rename(staged, folder); err != nil {
		return err
	}
	return c.usedNow(folder)
}

type heldFile struct {
	folder string
	bytes  int64
	used   time.Time
	lasts  bool
}

func (c *Cache) trimTo(limit int64) error {
	held, err := c.firstToLeave()
	if err != nil {
		return err
	}
	var total int64
	for _, file := range held {
		total += file.bytes
	}
	expired := c.Now().Add(-CacheKept)
	for _, file := range held {
		if total <= limit && (file.lasts || file.used.After(expired)) {
			break
		}
		if err := os.RemoveAll(file.folder); err != nil {
			return err
		}
		total -= file.bytes
	}
	return c.dropKeptWithoutFile()
}

func (c *Cache) firstToLeave() ([]heldFile, error) {
	profiles, err := foldersIn(c.held())
	if err != nil {
		return nil, err
	}
	lasting, err := c.lasting()
	if err != nil {
		return nil, err
	}
	var held []heldFile
	for _, profile := range profiles {
		folders, err := foldersIn(profile)
		if err != nil {
			return nil, err
		}
		for _, folder := range folders {
			file, err := readHeld(folder)
			if err != nil {
				return nil, err
			}
			file.lasts = lasting[folder]
			held = append(held, file)
		}
	}
	slices.SortFunc(held, func(a, b heldFile) int {
		switch {
		case a.lasts && !b.lasts:
			return 1
		case b.lasts && !a.lasts:
			return -1
		}
		return a.used.Compare(b.used)
	})
	return held, nil
}

func foldersIn(parent string) ([]string, error) {
	entries, err := os.ReadDir(parent)
	if errors.Is(err, os.ErrNotExist) {
		return nil, nil
	}
	var folders []string
	for _, entry := range entries {
		if entry.IsDir() {
			folders = append(folders, filepath.Join(parent, entry.Name()))
		}
	}
	return folders, err
}

func readHeld(folder string) (heldFile, error) {
	stat, err := os.Stat(folder)
	if err != nil {
		return heldFile{}, err
	}
	held := heldFile{folder: folder, used: stat.ModTime()}
	entries, err := os.ReadDir(folder)
	if err != nil {
		return heldFile{}, err
	}
	for _, entry := range entries {
		stat, err := entry.Info()
		if err != nil {
			return heldFile{}, err
		}
		held.bytes += stat.Size()
	}
	return held, nil
}
