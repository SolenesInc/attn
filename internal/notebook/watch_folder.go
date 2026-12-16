package notebook

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"sync"

	"github.com/victorarias/attn/internal/stepclock"
)

func NewFolderWatcher(clock *stepclock.Clock, folder string, cleanPath func(string) (string, error), onChange func(paths []string), report func(error)) *Watcher {
	clean := filepath.Clean(folder)
	backend := &folderBackend{
		folder: clean, report: report,
		changes: make(chan treeEvent), done: make(chan struct{}), stopped: make(chan struct{}),
	}
	backend.arm()
	go backend.loop()
	return startWatcher(clock, clean, "", cleanPath, onChange, backend)
}

type folderBackend struct {
	folder    string
	report    func(error)
	changes   chan treeEvent
	done      chan struct{}
	stopped   chan struct{}
	closeOnce sync.Once

	atPath   entryWatch
	atTarget entryWatch
	tree     treeBackend
}

type entryWatch struct {
	entry   string
	backend treeBackend
}

func watchEntryToward(path string) (entryWatch, error) {
	for {
		entry := firstEntryToCreate(path)
		backend, err := newFileBackend(entry)
		if entry == firstEntryToCreate(path) {
			return entryWatch{entry: entry, backend: backend}, err
		}
		if err == nil {
			_ = backend.Close()
		}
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

func (w entryWatch) events() <-chan treeEvent {
	if w.backend == nil {
		return nil
	}
	return w.backend.events()
}

func (w entryWatch) concerns(ev treeEvent) bool {
	path := filepath.Clean(ev.Path)
	return path == w.entry || path == filepath.Dir(w.entry)
}

func (w entryWatch) close() {
	if w.backend != nil {
		_ = w.backend.Close()
	}
}

func (b *folderBackend) arm() {
	var err error
	b.atPath, err = watchEntryToward(b.folder)
	b.failed(err)
	if target, linked := linkedTarget(b.folder); linked {
		b.atTarget, err = watchEntryToward(target)
		b.failed(err)
	}
	if isDir(b.folder) {
		b.tree, err = newTreeBackend(b.folder)
		b.failed(err)
	}
}

func (b *folderBackend) failed(err error) {
	if err != nil && !errors.Is(err, fs.ErrNotExist) && b.report != nil {
		b.report(err)
	}
}

func (b *folderBackend) disarm() {
	b.atPath.close()
	b.atTarget.close()
	if b.tree != nil {
		_ = b.tree.Close()
	}
	b.atPath, b.atTarget, b.tree = entryWatch{}, entryWatch{}, nil
}

func (b *folderBackend) rearm() treeEvent {
	b.disarm()
	b.arm()
	return treeEvent{Path: b.folder, IsDir: true, Rescan: true}
}

func (b *folderBackend) events() <-chan treeEvent { return b.changes }

func (b *folderBackend) Close() error {
	b.closeOnce.Do(func() { close(b.done) })
	<-b.stopped
	return nil
}

func (b *folderBackend) loop() {
	defer close(b.stopped)
	defer close(b.changes)
	defer b.disarm()
	for {
		var tree <-chan treeEvent
		if b.tree != nil {
			tree = b.tree.events()
		}
		var change treeEvent
		select {
		case <-b.done:
			return
		case ev, ok := <-b.atPath.events():
			if ok && !b.atPath.concerns(ev) {
				continue
			}
			change = b.rearm()
		case ev, ok := <-b.atTarget.events():
			if ok && !b.atTarget.concerns(ev) {
				continue
			}
			change = b.rearm()
		case ev, ok := <-tree:
			if ok {
				change = ev
			} else {
				change = b.rearm()
			}
		}
		select {
		case b.changes <- change:
		case <-b.done:
			return
		}
	}
}
