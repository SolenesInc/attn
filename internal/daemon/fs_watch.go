package daemon

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"

	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/views"
)

const maxFsWatchers = 16

type fsWatchKey struct {
	root string
	path string
}

func cleanFsWatchPath(raw string) (string, error) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return "", nil
	}
	clean, err := fsdoc.CleanPath(trimmed)
	if err != nil {
		return "", err
	}
	if strings.Contains(clean, "/") {
		return "", fmt.Errorf("fs_watch path must name a file directly inside root")
	}
	return clean, nil
}

func (d *Daemon) clientNotebookRoot(client *wsClient, root string) bool {
	own, err := d.notebookRoot(d.profileForClient(client))
	return err == nil && own == root
}

func (d *Daemon) handleFsWatch(client *wsClient, requestID, rawRoot, rawPath string) {
	root, err := d.resolveFsRoot(client, rawRoot)
	var path string
	if err == nil {
		path, err = cleanFsWatchPath(rawPath)
	}
	if err == nil && !d.clientNotebookRoot(client, root) {
		key := fsWatchKey{root: root, path: path}
		err = d.addFsWatchRef(client, key)
		if err == nil {
			if err = d.ensureWatcher(key); err != nil {
				d.dropFsWatchRef(client, key)
			}
		}
	}
	msg := protocol.FsWatchResultMessage{
		Event:     protocol.EventFsWatchResult,
		RequestID: requestID,
		Success:   err == nil,
	}
	if err == nil {
		msg.Root = protocol.Ptr(root)
	} else {
		msg.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, msg)
}

func (d *Daemon) handleFsUnwatch(client *wsClient, requestID, rawRoot, rawPath string) {
	root, err := d.resolveFsRoot(client, rawRoot)
	var path string
	if err == nil {
		path, err = cleanFsWatchPath(rawPath)
	}
	if err == nil {
		d.dropFsWatchRef(client, fsWatchKey{root: root, path: path})
	}
	msg := protocol.FsUnwatchResultMessage{
		Event:     protocol.EventFsUnwatchResult,
		RequestID: requestID,
		Success:   err == nil,
	}
	if err == nil {
		msg.Root = protocol.Ptr(root)
	} else {
		msg.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, msg)
}

func (d *Daemon) watchedRootCountLocked() (map[string]struct{}, int) {
	roots := make(map[string]struct{}, len(d.fsWatchRefs))
	for key := range d.fsWatchRefs {
		roots[key.root] = struct{}{}
	}
	return roots, len(roots)
}

func (d *Daemon) addFsWatchRef(client *wsClient, key fsWatchKey) error {
	d.fsWatchMu.Lock()
	defer d.fsWatchMu.Unlock()
	if d.fsWatchRefs == nil {
		d.fsWatchRefs = make(map[fsWatchKey]map[*wsClient]int)
	}
	refs, ok := d.fsWatchRefs[key]
	if !ok {
		roots, count := d.watchedRootCountLocked()
		if _, knownRoot := roots[key.root]; !knownRoot && count >= maxFsWatchers {
			return fmt.Errorf("too many watched roots")
		}
		refs = make(map[*wsClient]int)
		d.fsWatchRefs[key] = refs
	}
	refs[client]++
	return nil
}

func (d *Daemon) dropFsWatchRef(client *wsClient, key fsWatchKey) {
	d.fsWatchMu.Lock()
	refs, ok := d.fsWatchRefs[key]
	if ok {
		if refs[client] > 1 {
			refs[client]--
		} else {
			delete(refs, client)
		}
		if len(refs) == 0 {
			delete(d.fsWatchRefs, key)
		}
	}
	released := ok && len(refs) == 0
	d.fsWatchMu.Unlock()
	if released {
		d.pruneRootWatchers()
	}
}

func (d *Daemon) dropFsWatchClient(client *wsClient) {
	d.fsWatchMu.Lock()
	released := false
	for key, refs := range d.fsWatchRefs {
		if _, held := refs[client]; !held {
			continue
		}
		delete(refs, client)
		if len(refs) == 0 {
			delete(d.fsWatchRefs, key)
			released = true
		}
	}
	d.fsWatchMu.Unlock()
	if released {
		d.pruneRootWatchers()
	}
}

func (d *Daemon) sendFsChangedToWatchers(root string, msg protocol.FsChangedMessage) {
	rescan := slices.Contains(msg.Paths, ".")
	full := map[*wsClient]struct{}{}
	filtered := map[*wsClient][]string{}
	d.fsWatchMu.Lock()
	for key, refs := range d.fsWatchRefs {
		if key.root != root {
			continue
		}
		if key.path == "" {
			for c := range refs {
				full[c] = struct{}{}
				delete(filtered, c)
			}
			continue
		}
		if !rescan && !slices.Contains(msg.Paths, key.path) {
			continue
		}
		for c := range refs {
			if _, all := full[c]; !all {
				filtered[c] = append(filtered[c], key.path)
			}
		}
	}
	d.fsWatchMu.Unlock()
	isNotebook := d.isNotebookRoot(root)
	for c := range full {
		if isNotebook && d.clientNotebookRoot(c, root) {
			continue
		}
		d.sendToClient(c, msg)
	}
	for c, paths := range filtered {
		if isNotebook && d.clientNotebookRoot(c, root) {
			continue
		}
		sort.Strings(paths)
		narrow := msg
		narrow.Paths = paths
		d.sendToClient(c, narrow)
	}
}

func (d *Daemon) fileChanged(key fsWatchKey, paths []string) {
	d.notifyOpenLocalLiveDocs(key.root, paths)
	d.fsWatchMu.Lock()
	rootRefs := d.fsWatchRefs[fsWatchKey{root: key.root}]
	refs := d.fsWatchRefs[key]
	clients := make([]*wsClient, 0, len(refs))
	for c := range refs {
		if _, hasRoot := rootRefs[c]; !hasRoot {
			clients = append(clients, c)
		}
	}
	d.fsWatchMu.Unlock()
	if len(clients) == 0 {
		return
	}
	isNotebook := d.isNotebookRoot(key.root)
	msg := protocol.FsChangedMessage{
		Event:  protocol.EventFsChanged,
		Paths:  paths,
		Origin: originExternal,
		Root:   key.root,
	}
	for _, c := range clients {
		if isNotebook && d.clientNotebookRoot(c, key.root) {
			continue
		}
		d.sendToClient(c, msg)
	}
}

func openFsWatch(clock *stepclock.Clock, root, onlyFile string, changed func([]string)) (*notebook.Watcher, error) {
	if onlyFile == "" {
		return notebook.NewWatcher(clock, root, fsdoc.CleanPath, changed)
	}
	return notebook.NewFileWatcher(clock, filepath.Join(root, onlyFile), changed)
}

func openFolderWatch(clock *stepclock.Clock, folder string, changed func(), failed func(error)) *notebook.FolderWatcher {
	return notebook.NewFolderWatcher(clock, folder, views.ViewFile, changed, failed)
}

func (d *Daemon) ensureNotebookWatcher(root string) {
	if info, err := os.Stat(root); err != nil || !info.IsDir() {
		return
	}
	if err := d.ensureWatcher(fsWatchKey{root: root}); err != nil {
		d.logf("notebook watcher: failed to watch %s: %v", root, err)
	}
}

func (d *Daemon) ensureWatcher(key fsWatchKey) error {
	select {
	case <-d.life.Done():
		return nil
	default:
	}
	d.rootWatcherMu.Lock()
	if key.path != "" {
		d.fsWatchMu.Lock()
		_, held := d.fsWatchRefs[key]
		d.fsWatchMu.Unlock()
		if !held {
			d.rootWatcherMu.Unlock()
			return nil
		}
	}
	if d.rootWatchers[key] != nil || (key.path != "" && d.rootWatchers[fsWatchKey{root: key.root}] != nil) {
		d.rootWatcherMu.Unlock()
		return nil
	}
	var onChange func([]string)
	if key.path == "" {
		onChange = func(paths []string) { d.rootChanged(key.root, paths) }
	} else {
		onChange = func(paths []string) { d.fileChanged(key, paths) }
	}
	w, err := d.fsWatch(d.clock, key.root, key.path, onChange)
	if err != nil {
		d.rootWatcherMu.Unlock()
		return err
	}
	if d.rootWatchers == nil {
		d.rootWatchers = make(map[fsWatchKey]*notebook.Watcher)
	}
	d.rootWatchers[key] = w
	var superseded []*notebook.Watcher
	if key.path == "" {
		for existing, ew := range d.rootWatchers {
			if existing.root == key.root && existing.path != "" {
				delete(d.rootWatchers, existing)
				superseded = append(superseded, ew)
			}
		}
	}
	d.rootWatcherMu.Unlock()
	for _, ew := range superseded {
		_ = ew.Close()
	}
	return nil
}

func (d *Daemon) mutateRoot(root string, mutate func() []notebook.SelfWrite) {
	type entry struct {
		path string
		w    *notebook.Watcher
	}
	d.rootWatcherMu.Lock()
	var matching []entry
	for key, w := range d.rootWatchers {
		if key.root == root && w != nil {
			matching = append(matching, entry{path: key.path, w: w})
		}
	}
	d.rootWatcherMu.Unlock()
	switch len(matching) {
	case 0:
		mutate()
	case 1:
		matching[0].w.Mutate(mutate)
	default:
		sort.Slice(matching, func(i, j int) bool { return matching[i].path < matching[j].path })
		var writes []notebook.SelfWrite
		var nest func(int)
		nest = func(i int) {
			if i == len(matching) {
				writes = mutate()
				return
			}
			matching[i].w.Mutate(func() []notebook.SelfWrite {
				nest(i + 1)
				return writes
			})
		}
		nest(0)
	}
}

func (d *Daemon) pruneRootWatchers() {
	recursiveRoots := d.notebookRoots()
	d.rootWatcherMu.Lock()
	d.fsWatchMu.Lock()
	var needFiles []fsWatchKey
	for key := range d.fsWatchRefs {
		if key.path == "" {
			recursiveRoots[key.root] = struct{}{}
		}
	}
	kept := make(map[fsWatchKey]struct{}, len(recursiveRoots)+len(d.fsWatchRefs))
	for root := range recursiveRoots {
		kept[fsWatchKey{root: root}] = struct{}{}
	}
	for key := range d.fsWatchRefs {
		if key.path != "" {
			if _, covered := recursiveRoots[key.root]; !covered {
				kept[key] = struct{}{}
				if d.rootWatchers[key] == nil {
					needFiles = append(needFiles, key)
				}
			}
		}
	}
	d.fsWatchMu.Unlock()
	var stale []*notebook.Watcher
	for key, w := range d.rootWatchers {
		if _, used := kept[key]; !used {
			delete(d.rootWatchers, key)
			stale = append(stale, w)
		}
	}
	d.rootWatcherMu.Unlock()
	for _, key := range needFiles {
		if err := d.ensureWatcher(key); err != nil {
			d.logf("fs watcher: failed to downgrade %s/%s: %v", key.root, key.path, err)
		}
	}
	for _, w := range stale {
		_ = w.Close()
	}
}

func (d *Daemon) stopRootWatchers() {
	d.rootWatcherMu.Lock()
	watchers := d.rootWatchers
	d.rootWatchers = nil
	d.rootWatcherMu.Unlock()
	for _, w := range watchers {
		_ = w.Close()
	}
}
