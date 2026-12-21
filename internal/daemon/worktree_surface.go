package daemon

import (
	"context"
	"encoding/json"
	"net"
	"time"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const defaultWorktreeListLimit = 20

const maxWorktreeListLimit = 5000

func (d *Daemon) worktreeListResult(mainRepo string, limit int, access worktreeAccess) *protocol.WorktreeListResult {
	if limit <= 0 {
		limit = maxWorktreeListLimit
	}
	if limit > maxWorktreeListLimit {
		limit = maxWorktreeListLimit
	}

	var rows []*store.Worktree
	if mainRepo != "" {
		mainRepo = localMachine().canonicalize(mainRepo).path
		rows = d.store.ListWorktreesByRepo(mainRepo)
	} else {
		rows = d.store.ListWorktrees()
	}

	omitted := 0
	if len(rows) > limit {
		omitted = len(rows) - limit
		rows = rows[:limit]
	}

	result := &protocol.WorktreeListResult{
		Worktrees:    make([]protocol.Worktree, 0, len(rows)),
		Repositories: make([]protocol.WorktreeRepository, 0),
		Omitted:      omitted,
		Saved:        d.savedWorktrees(mainRepo, access),
	}
	seenRepo := make(map[string]bool)
	for _, row := range rows {
		result.Worktrees = append(result.Worktrees, protocolWorktree(row))
		if seenRepo[row.MainRepo] {
			continue
		}
		seenRepo[row.MainRepo] = true
		repo := protocol.WorktreeRepository{MainRepo: row.MainRepo}
		if record := d.store.RepoIntegrationBranch(row.MainRepo); record != nil {
			repo.IntegrationBranch = protocol.Ptr(record.Branch)
			repo.IntegrationSource = protocol.Ptr(record.Source)
		}
		result.Repositories = append(result.Repositories, repo)
	}
	return result
}

func (d *Daemon) setWorktreeKeep(ctx context.Context, path string, keep bool) (*protocol.Worktree, error) {
	var result *protocol.Worktree
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(ctx, func(protection foregroundCleanupProtection) error {
		var err error
		result, err = d.setWorktreeKeepProtected(protection, path, keep)
		return err
	})
	return result, err
}

func (d *Daemon) setWorktreeKeepProtected(_ foregroundCleanupProtection, path string, keep bool) (*protocol.Worktree, error) {
	path = localMachine().canonicalize(path).path
	if !d.store.SetWorktreePin(path, keep, time.Now()) {
		return nil, &worktreeNotFoundError{path: path}
	}
	wt := d.store.GetWorktree(path)
	if wt == nil {
		return nil, &worktreeNotFoundError{path: path}
	}
	if keep {
		d.store.SetWorktreeSweep(path, store.WorktreeSweepPinned, "kept forever by you", time.Time{})
	} else {
		d.store.SetWorktreeSweep(path, store.WorktreeSweepUnknown, "unpinned; the next sweep decides", time.Time{})
	}
	wt = d.store.GetWorktree(path)
	d.publishWorktreeState(wt)
	out := protocolWorktree(wt)
	return &out, nil
}

func (d *Daemon) worktreeSweepLogResult(mainRepo string, limit int) *protocol.WorktreeSweepLogResult {
	if limit <= 0 {
		limit = defaultWorktreeListLimit
	}
	if limit > maxWorktreeListLimit {
		limit = maxWorktreeListLimit
	}
	entries, omitted := d.store.WorktreeSweepLog(mainRepo, limit)
	result := &protocol.WorktreeSweepLogResult{
		Entries: make([]protocol.WorktreeSweepEntry, 0, len(entries)),
		Omitted: omitted,
	}
	for _, entry := range entries {
		result.Entries = append(result.Entries, protocolSweepEntry(entry))
	}
	return result
}

func (d *Daemon) queueWorktreeRefresh() bool {
	queue := d.jobQueueRef()
	if queue == nil {
		return false
	}
	if _, err := queue.Enqueue(worktreeSweepKind, jobs.EnqueueOptions{
		UniqueKey: jobs.CronKey, RunNow: true,
	}); err != nil {
		d.logf("worktree refresh: queueing a pass: %v", err)
		return false
	}
	return true
}

func (d *Daemon) handleWorktreeList(conn net.Conn, msg *protocol.WorktreeListMessage, caller protocol.SessionID, callerProfile string) {
	profile, err := d.socketWorktreeProfile(caller, callerProfile, protocol.Deref(msg.Profile))
	if err != nil && protocol.Deref(msg.Profile) != "" {
		d.sendError(conn, err.Error())
		return
	}
	result := d.worktreeListResult(protocol.Deref(msg.MainRepo), int(protocol.Deref(msg.Limit)), d.worktreeAccessFor(d.life.Context(), profile))
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, WorktreeListResult: result})
}

func (d *Daemon) handleWorktreeKeep(ctx context.Context, conn net.Conn, msg *protocol.WorktreeKeepMessage) {
	ctx, cancel := d.connectionContext(ctx, conn)
	defer cancel()
	wt, err := d.setWorktreeKeep(ctx, msg.Path, msg.Keep)
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{
		Ok:                 true,
		WorktreeKeepResult: &protocol.WorktreeKeepResult{Worktree: *wt},
	})
}

func (d *Daemon) handleWorktreeSweepLog(conn net.Conn, msg *protocol.WorktreeSweepLogMessage) {
	result := d.worktreeSweepLogResult(protocol.Deref(msg.MainRepo), int(protocol.Deref(msg.Limit)))
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, WorktreeSweepLogResult: result})
}

func (d *Daemon) handleWorktreeRefresh(conn net.Conn, _ *protocol.WorktreeRefreshMessage) {
	_ = json.NewEncoder(conn).Encode(protocol.Response{
		Ok:                    true,
		WorktreeRefreshResult: &protocol.WorktreeRefreshResult{Queued: d.queueWorktreeRefresh()},
	})
}

func (d *Daemon) handleWorktreeListWS(client *wsClient, msg *protocol.WorktreeListMessage) {
	result := d.worktreeListResult(protocol.Deref(msg.MainRepo), int(protocol.Deref(msg.Limit)), d.worktreeAccessFor(d.life.Context(), client.selectedProfile()))
	d.sendToClient(client, &protocol.WebSocketEvent{
		Event:              protocol.EventWorktreeListResult,
		RequestID:          msg.RequestID,
		Success:            protocol.Ptr(true),
		WorktreeListResult: result,
	})
}

func (d *Daemon) handleWorktreeKeepWS(client *wsClient, msg *protocol.WorktreeKeepMessage) {
	event := &protocol.WebSocketEvent{
		Event: protocol.EventWorktreeKeepResult, RequestID: msg.RequestID, Success: protocol.Ptr(true),
	}
	wt, err := d.setWorktreeKeep(d.life.Context(), msg.Path, msg.Keep)
	if err != nil {
		event.Success = protocol.Ptr(false)
		event.Error = protocol.Ptr(err.Error())
	} else {
		event.Worktrees = []protocol.Worktree{*wt}
	}
	d.sendToClient(client, event)
}

func (d *Daemon) handleWorktreeSweepLogWS(client *wsClient, msg *protocol.WorktreeSweepLogMessage) {
	result := d.worktreeSweepLogResult(protocol.Deref(msg.MainRepo), int(protocol.Deref(msg.Limit)))
	d.sendToClient(client, &protocol.WebSocketEvent{
		Event:                  protocol.EventWorktreeSweepLogResult,
		RequestID:              msg.RequestID,
		Success:                protocol.Ptr(true),
		WorktreeSweepLogResult: result,
	})
}

func (d *Daemon) handleWorktreeRefreshWS(client *wsClient, msg *protocol.WorktreeRefreshMessage) {
	d.sendToClient(client, &protocol.WebSocketEvent{
		Event:     protocol.EventWorktreeRefreshResult,
		RequestID: msg.RequestID,
		Success:   protocol.Ptr(d.queueWorktreeRefresh()),
	})
}

func (d *Daemon) projectWorktreeStateChanged(ev bus.Event) {
	worktree, ok := decodeFact[protocol.Worktree](d, ev)
	if !ok {
		return
	}
	d.wsHub.PublishGlobal(&protocol.WebSocketEvent{
		Event:     protocol.EventWorktreeStateChanged,
		Worktrees: []protocol.Worktree{worktree},
	})
}

func (d *Daemon) projectWorktreeSwept(ev bus.Event) {
	entry, ok := decodeFact[protocol.WorktreeSweepEntry](d, ev)
	if !ok {
		return
	}
	d.wsHub.PublishGlobal(&protocol.WebSocketEvent{
		Event:      protocol.EventWorktreeSwept,
		SweepEntry: &entry,
	})
}
