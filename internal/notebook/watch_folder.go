package notebook

import (
	"errors"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/stepclock"
)

type FolderWatcher struct {
	watcher *Watcher
	backend *folderBackend
}

func NewFolderWatcher(clock *stepclock.Clock, folder, mainFile string, onChange func(), report func(error)) *FolderWatcher {
	clean := filepath.Clean(folder)
	b := &folderBackend{
		folder: clean, main: filepath.Join(clean, mainFile), report: report,
		changes: make(chan treeEvent), done: make(chan struct{}),
	}
	b.setFiles(nil)
	w := startWatcher(clock, clean, mainFile, nil, func([]string) { onChange() }, b)
	return &FolderWatcher{watcher: w, backend: b}
}

func (w *FolderWatcher) SetFiles(files []string) {
	if w != nil {
		w.backend.setFiles(files)
	}
}

func (w *FolderWatcher) Close() error {
	if w == nil {
		return nil
	}
	return w.watcher.Close()
}

type folderBackend struct {
	folder  string
	main    string
	report  func(error)
	changes chan treeEvent
	done    chan struct{}
	wg      sync.WaitGroup

	mu      sync.Mutex
	files   []string
	watches map[string]treeBackend
	entries map[string]bool
}

func (b *folderBackend) setFiles(files []string) {
	b.mu.Lock()
	defer b.mu.Unlock()
	select {
	case <-b.done:
		return
	default:
	}
	b.files = slices.Clone(files)
	b.arm()
}

func (b *folderBackend) watchEntryToward(path string, rearm bool) {
	for {
		entry := firstEntryToCreate(path)
		key := fileWatchKey(entry)
		if b.watches[key] == nil {
			backend, err := newFileBackend(entry)
			if entry != firstEntryToCreate(path) {
				if err == nil {
					_ = backend.Close()
				}
				continue
			}
			if err != nil {
				b.failed(err)
				return
			}
			b.watches[key] = backend
			b.wg.Go(func() { b.forward(key, filepath.Dir(entry), backend) })
		}
		b.entries[entry] = b.entries[entry] || rearm || entry != path
		return
	}
}

func firstEntryToCreate(path string) string {
	entry := path
	for parent := filepath.Dir(entry); parent != entry && !isDir(parent); parent = filepath.Dir(entry) {
		entry = parent
	}
	return entry
}

func isDir(path string) bool {
	info, err := os.Stat(path)
	return err == nil && info.IsDir()
}

func linkedTarget(path string) (string, bool) {
	target, err := os.Readlink(path)
	if err != nil {
		return "", false
	}
	if resolved, err := filepath.EvalSymlinks(path); err == nil {
		return resolved, true
	}
	if !filepath.IsAbs(target) {
		dir := filepath.Dir(path)
		if real, err := filepath.EvalSymlinks(dir); err == nil {
			dir = real
		}
		target = filepath.Join(dir, target)
	}
	return filepath.Clean(target), true
}

func (b *folderBackend) arm() {
	if b.watches == nil {
		b.watches = make(map[string]treeBackend)
	}
	stale := maps.Clone(b.watches)
	b.entries = make(map[string]bool)
	b.watchFollowingLink(b.folder, true)
	if isDir(b.folder) {
		b.watchFile(b.main)
		for _, file := range b.files {
			b.watchFile(file)
		}
	}
	for entry := range b.entries {
		delete(stale, fileWatchKey(entry))
	}
	for key, w := range stale {
		delete(b.watches, key)
		_ = w.Close()
	}
}

func (b *folderBackend) watchFile(file string) {
	b.watchFollowingLink(file, false)
	below := b.folder + string(filepath.Separator)
	for dir := filepath.Dir(file); strings.HasPrefix(dir, below); dir = filepath.Dir(dir) {
		b.watchFollowingLink(dir, true)
	}
}

func (b *folderBackend) watchFollowingLink(path string, rearm bool) {
	b.watchEntryToward(path, rearm)
	if target, linked := linkedTarget(path); linked {
		b.entries[path] = true
		b.watchEntryToward(target, rearm)
	}
}

func (b *folderBackend) failed(err error) {
	if err != nil && !errors.Is(err, fs.ErrNotExist) && b.report != nil {
		b.report(err)
	}
}

func (b *folderBackend) disarm() {
	for _, w := range b.watches {
		_ = w.Close()
	}
	b.watches = nil
}

func (b *folderBackend) events() <-chan treeEvent { return b.changes }

func (b *folderBackend) Close() error {
	b.mu.Lock()
	close(b.done)
	b.disarm()
	b.mu.Unlock()
	b.wg.Wait()
	close(b.changes)
	return nil
}

func (b *folderBackend) forward(key, dir string, backend treeBackend) {
	for {
		ev, ok := <-backend.events()
		b.mu.Lock()
		if b.watches[key] != backend {
			b.mu.Unlock()
			return
		}
		rearm, watched := b.entries[ev.Path]
		if !ok || rearm || ev.Path == dir {
			b.disarm()
			b.arm()
			watched = true
		}
		b.mu.Unlock()
		if watched {
			select {
			case b.changes <- treeEvent{Rescan: true}:
			case <-b.done:
				return
			}
		}
	}
}
