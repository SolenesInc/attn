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

// FolderName and HeldName are where a machine's data folder keeps brought files, and the app names
// a file sent to an agent by them.
const (
	FolderName = "file-cache"
	HeldName   = "files"
)

type Key struct {
	Profile string `json:"profile"`
	Machine string `json:"machine"`
	Path    string `json:"path"`
	Version string `json:"version"`
}

type Cache struct {
	Folder string
	Limit  int64
	Now    func() time.Time

	mu sync.Mutex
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
	return failed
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
	if err := os.RemoveAll(c.held()); err != nil {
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

func (c *Cache) folderOf(key Key) (string, error) {
	named, err := json.Marshal(key)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(named)
	return filepath.Join(c.held(), key.Profile, hex.EncodeToString(sum[:])), nil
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
}

func (c *Cache) trimTo(limit int64) error {
	held, err := c.oldestFirst()
	if err != nil {
		return err
	}
	var total int64
	for _, file := range held {
		total += file.bytes
	}
	expired := c.Now().Add(-CacheKept)
	for _, file := range held {
		if total <= limit && file.used.After(expired) {
			return nil
		}
		if err := os.RemoveAll(file.folder); err != nil {
			return err
		}
		total -= file.bytes
	}
	return nil
}

func (c *Cache) oldestFirst() ([]heldFile, error) {
	profiles, err := foldersIn(c.held())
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
			held = append(held, file)
		}
	}
	slices.SortFunc(held, func(a, b heldFile) int { return a.used.Compare(b.used) })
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
