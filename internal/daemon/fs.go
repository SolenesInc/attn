package daemon

import (
	"errors"
	"fmt"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
)

var (
	errFsRootOutsideApp      = errors.New("fs root requires the authenticated attn app client")
	errSaveForAnotherProfile = errors.New("saving a file for another profile requires the authenticated attn app client")
)

func (d *Daemon) resolveFsRoot(client *wsClient, raw string) (string, error) {
	if strings.TrimSpace(raw) != "" && !client.isTrustedAppClient() {
		return "", errFsRootOutsideApp
	}
	return d.fsRootIn(client.selectedProfile(), raw)
}

func (d *Daemon) fsRootIn(profileID, raw string) (string, error) {
	if strings.TrimSpace(raw) == "" {
		return d.notebookRoot(profileID)
	}
	if d.fileCache.BroughtFor(profileID, raw) {
		return filepath.Clean(raw), nil
	}
	resolved, err := normalizeExternalRoot(raw)
	if err != nil {
		return "", fmt.Errorf("fs root %w", err)
	}
	return resolved, nil
}

func (d *Daemon) fsStoreFor(client *wsClient, rawRoot string) (*fsdoc.Store, string, error) {
	root, err := d.resolveFsRoot(client, rawRoot)
	if err != nil {
		return nil, "", err
	}
	return d.watchedFsStore(client.selectedProfile(), root), root, nil
}

func (d *Daemon) fsStoreForSave(call appCall, msg *protocol.FsWriteMessage) (*fsdoc.Store, string, error) {
	rawRoot, profileID := protocol.Deref(msg.Root), call.profile
	if madeIn := protocol.Deref(msg.ProfileID); madeIn != "" && madeIn != profileID {
		if !call.trusted {
			return nil, "", errSaveForAnotherProfile
		}
		profileID = madeIn
	}
	if strings.TrimSpace(rawRoot) != "" && !call.trusted {
		return nil, "", errFsRootOutsideApp
	}
	root, err := d.fsRootIn(profileID, rawRoot)
	if err != nil {
		return nil, "", err
	}
	return d.watchedFsStore(profileID, root), root, nil
}

func (d *Daemon) watchedFsStore(profileID, root string) *fsdoc.Store {
	if d.isNotebookRoot(root) {
		d.ensureNotebookWatcher(root)
	}
	return d.fsStoreIn(profileID, root)
}

func (d *Daemon) fsStoreIn(profileID, root string) *fsdoc.Store {
	return d.fsStore(root).Refusing(d.notebooksOfOthers(profileID).refuse)
}

func (d *Daemon) fsStore(root string) *fsdoc.Store {
	root = filepath.Clean(root)
	d.fsMu.Lock()
	defer d.fsMu.Unlock()
	if d.fsStores == nil {
		d.fsStores = make(map[string]*fsdoc.Store)
	}
	store, ok := d.fsStores[root]
	if !ok {
		store = fsdoc.NewStore(root)
		d.fsStores[root] = store
	}
	return store
}

func (d *Daemon) broadcastFsChanged(root, origin string, paths ...string) {
	msg := protocol.FsChangedMessage{
		Event:  protocol.EventFsChanged,
		Paths:  paths,
		Origin: origin,
		Root:   root,
	}
	if d.isNotebookRoot(root) {
		d.sendFsChangedToNotebookClients(root, msg)
	}
	d.sendFsChangedToWatchers(root, msg)
}

func (d *Daemon) sendFsChangedToNotebookClients(root string, msg protocol.FsChangedMessage) {
	if d.wsHub == nil {
		return
	}
	roots := map[string]string{}
	d.wsHub.ForEachClient(func(client *wsClient) {
		profileID := client.selectedProfile()
		clientRoot, ok := roots[profileID]
		if !ok {
			clientRoot, _ = d.notebookRoot(profileID)
			roots[profileID] = clientRoot
		}
		if clientRoot == root {
			d.sendToClient(client, msg)
		}
	})
}

func (d *Daemon) registerFileCommands(commands *commandRegistry) {
	onAppCall(commands, protocol.CmdBrowseDirectory, besideClient, servedInRecovery, d.handleBrowseDirectoryWS)
	onAppCall(commands, protocol.CmdInspectPath, besideClient, servedInRecovery, d.handleInspectPathWS)
	onApp(commands, protocol.CmdFsList, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.FsListMessage) {
		d.sendFsListWSResult(client, protocol.Deref(msg.RequestID), protocol.Deref(msg.Path), protocol.Deref(msg.Root))
	})
	onApp(commands, protocol.CmdFsRead, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.FsReadMessage) {
		d.sendFsReadWSResult(client, protocol.Deref(msg.RequestID), msg.Path, protocol.Deref(msg.Root))
	})
	onAppCall(commands, protocol.CmdFsWrite, besideClient, servedInRecovery, d.handleFsWrite)
	onApp(commands, protocol.CmdFsExists, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.FsExistsMessage) {
		d.sendFsExistsWSResult(client, protocol.Deref(msg.RequestID), msg.Path, protocol.Deref(msg.Root))
	})
	onApp(commands, protocol.CmdFsExistsMany, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.FsExistsManyMessage) {
		d.sendFsExistsManyWSResult(client, protocol.Deref(msg.RequestID), msg.Paths, protocol.Deref(msg.Root))
	})
	onApp(commands, protocol.CmdFsWatch, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.FsWatchMessage) {
		d.handleFsWatch(client, protocol.Deref(msg.RequestID), protocol.Deref(msg.Root), protocol.Deref(msg.Path))
	})
	onApp(commands, protocol.CmdFsUnwatch, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.FsUnwatchMessage) {
		d.handleFsUnwatch(client, protocol.Deref(msg.RequestID), protocol.Deref(msg.Root), protocol.Deref(msg.Path))
	})
	onApp(commands, protocol.CmdFsIndex, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.FsIndexMessage) {
		d.handleFsIndex(client, protocol.Deref(msg.RequestID), protocol.Deref(msg.Root), msg.Extensions)
	})
	onApp(commands, protocol.CmdNotebookBacklinks, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.NotebookBacklinksMessage) {
		d.sendNotebookBacklinksWSResult(client, protocol.Deref(msg.RequestID), msg.Path)
	})
}

func (d *Daemon) sendFsListWSResult(client *wsClient, requestID, path, rawRoot string) {
	var entries []protocol.FsEntry
	store, _, err := d.fsStoreFor(client, rawRoot)
	if err == nil {
		var list []fsdoc.Entry
		if list, err = store.List(path); err == nil {
			entries = fsEntriesToProtocol(list)
		}
	}
	msg := protocol.FsListResultMessage{
		Event:     protocol.EventFsListResult,
		RequestID: requestID,
		Success:   err == nil,
		Entries:   entries,
	}
	if err != nil {
		msg.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, msg)
}

func (d *Daemon) sendFsReadWSResult(client *wsClient, requestID, path, rawRoot string) {
	var result *protocol.FsReadResult
	store, _, err := d.fsStoreFor(client, rawRoot)
	if err == nil {
		var content []byte
		var hash string
		if content, hash, err = store.Read(path); err == nil {
			result = &protocol.FsReadResult{Path: path, Content: string(content), Hash: hash}
		}
	}
	msg := protocol.FsReadResultMessage{
		Event:     protocol.EventFsReadResult,
		RequestID: requestID,
		Success:   err == nil,
		Result:    result,
	}
	if err != nil {
		msg.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, msg)
}

func (d *Daemon) handleFsWrite(call appCall, msg *protocol.FsWriteMessage) {
	path, content := msg.Path, msg.Content
	var result *protocol.FsWriteResult
	store, root, err := d.fsStoreForSave(call, msg)
	if err == nil && d.fileCache.Holds(filepath.Join(root, filepath.FromSlash(path))) {
		err = fmt.Errorf("%s is a copy that attn brought from another machine; change it there", filepath.Base(path))
	}
	if err == nil {
		changed := path
		if rel, cerr := fsdoc.CleanPath(path); cerr == nil {
			changed = rel
		}
		var hash string
		var conflict *fsdoc.Conflict
		d.mutateRoot(root, func() []notebook.SelfWrite {
			hash, conflict, err = store.Write(path, []byte(content), protocol.Deref(msg.BaseHash))
			if err != nil || conflict != nil {
				return nil
			}
			return []notebook.SelfWrite{{Rel: changed, Hash: hash}}
		})
		if err == nil {
			result = &protocol.FsWriteResult{Path: changed}
			if conflict != nil {
				result.Conflict = true
				if conflict.CurrentHash != "" {
					result.CurrentHash = protocol.Ptr(conflict.CurrentHash)
				}
			} else {
				result.Hash = protocol.Ptr(hash)
				d.broadcastFsChanged(root, originUI, changed)
				d.syncLocalWrittenTileDocument(filepath.Join(root, filepath.FromSlash(changed)), content, hash)
			}
		}
	}
	answer := protocol.FsWriteResultMessage{
		Event:     protocol.EventFsWriteResult,
		RequestID: protocol.Deref(msg.RequestID),
		Success:   err == nil,
		Result:    result,
	}
	if err != nil {
		answer.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(call.client, answer)
}

func (d *Daemon) sendFsExistsWSResult(client *wsClient, requestID, path, rawRoot string) {
	var result *protocol.FsExistsResult
	store, _, err := d.fsStoreFor(client, rawRoot)
	if err == nil {
		var exists bool
		if exists, err = store.Exists(path); err == nil {
			result = &protocol.FsExistsResult{Path: path, Exists: exists}
		}
	}
	msg := protocol.FsExistsResultMessage{
		Event:     protocol.EventFsExistsResult,
		RequestID: requestID,
		Success:   err == nil,
		Result:    result,
	}
	if err != nil {
		msg.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, msg)
}

func (d *Daemon) sendFsExistsManyWSResult(client *wsClient, requestID string, paths []string, rawRoot string) {
	msg := protocol.FsExistsManyResultMessage{Event: protocol.EventFsExistsManyResult, RequestID: requestID}
	store, _, err := d.fsStoreFor(client, rawRoot)
	if err != nil {
		msg.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, msg)
		return
	}
	results := make([]protocol.FsExistsResult, 0, len(paths))
	for _, path := range paths {
		if exists, err := store.Exists(path); err == nil {
			results = append(results, protocol.FsExistsResult{Path: path, Exists: exists})
		}
	}
	msg.Success = true
	msg.Results = results
	d.sendToClient(client, msg)
}

func (d *Daemon) isNotebookRoot(root string) bool {
	_, ok := d.notebookRoots()[root]
	return ok
}

func fsEntriesToProtocol(entries []fsdoc.Entry) []protocol.FsEntry {
	out := make([]protocol.FsEntry, len(entries))
	for i, e := range entries {
		out[i] = protocol.FsEntry{
			Path:  e.Path,
			Name:  e.Name,
			IsDir: e.IsDir,
			Size:  int(e.Size),
		}
		if e.Modified != "" {
			out[i].Modified = protocol.Ptr(e.Modified)
		}
	}
	return out
}
