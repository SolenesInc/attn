package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/machinehealth"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const addedOutsideAttnReason = "git lists it but no attn session or seed ever worked in it, so it stays until you remove it"

func (d *Daemon) previewWorktreeRemovals(ctx context.Context, now time.Time, access worktreeAccess, progress func(protocol.WorktreeRemovalPreviewProgress)) (protocol.WorktreeRemovalPreview, error) {
	plan, err := d.decideWorktreeRemovals(ctx, now, worktreeDecision{lane: gitInteractive, progress: progress, dirty: d.sweepSavesUnfinishedChanges(), access: access})
	if err != nil {
		return protocol.WorktreeRemovalPreview{}, err
	}
	preview := protocol.WorktreeRemovalPreview{
		Decisions:       make([]protocol.WorktreeRemovalDecision, 0, len(plan.decisions)),
		Volumes:         []protocol.WorktreeRemovalVolume{},
		IdleDays:        int(d.worktreeSweepIdle().Hours() / 24),
		RecentFloorDays: int(worktreeRecentUseFloor.Hours() / 24),
		LowSpaceBytes:   int(worktreeLowSpace),
	}
	for i, decision := range plan.decisions {
		out := protocol.WorktreeRemovalDecision{
			Path:     decision.path,
			MainRepo: plan.rows[i].MainRepo,
			Branch:   protocol.Ptr(liveBranchOf(plan.rows[i], plan.states)),
			Action:   protocol.WorktreeRemovalAction(decision.action),
			Reasons:  decision.reasons,
		}
		if !decision.lastUse.IsZero() {
			out.LastUseAt = protocol.Ptr(decision.lastUse.UTC().Format(time.RFC3339))
		}
		if !decision.eligibleAt.IsZero() {
			out.EligibleAt = protocol.Ptr(decision.eligibleAt.UTC().Format(time.RFC3339))
		}
		if decision.measured {
			out.ReclaimableBytes = protocol.Ptr(int(decision.reclaimable))
		}
		preview.Decisions = append(preview.Decisions, out)
	}
	for _, disk := range plan.disks {
		preview.Volumes = append(preview.Volumes, protocol.WorktreeRemovalVolume{Path: disk.Path, FreeBytes: int(disk.Free)})
	}
	return preview, nil
}

type worktreeDecision struct {
	lane     gitLane
	progress func(protocol.WorktreeRemovalPreviewProgress)
	dirty    bool
	access   worktreeAccess
	known    func(row *store.Worktree, lastUse time.Time) (worktreeHold, bool)
	read     func(row *store.Worktree, holds []worktreeHold)
}

type worktreeRemovalPlan struct {
	rows      []*store.Worktree
	states    map[string]git.WorktreeState
	decisions []worktreeRemovalDecision
	disks     []machinevitals.Disk
}

func (d *Daemon) decideWorktreeRemovals(ctx context.Context, now time.Time, how worktreeDecision) (worktreeRemovalPlan, error) {
	rows := d.store.ListWorktrees()
	if how.access.profile != "" {
		filtered := make([]*store.Worktree, 0, len(rows))
		for _, row := range rows {
			if how.access.allows("", row.Path) {
				filtered = append(filtered, row)
			}
		}
		rows = filtered
	}
	evidence := d.readWorktreeEvidence(ctx, rows, how.lane)
	if how.access.profile != "" {
		ownLive := make([]liveSession, 0, len(evidence.machine.live))
		for _, s := range evidence.machine.live {
			if d.sessionProfileOwner(protocol.SessionID(s.id)) == how.access.profile {
				ownLive = append(ownLive, s)
			}
		}
		evidence.machine.live = ownLive
	}
	var roots []string
	for _, row := range rows {
		roots = append(roots, row.Path)
	}
	vitals, vitalsErr := d.vitals.Read(ctx, roots, true)
	volumeOf, volumes := worktreeVolumes(vitals.Disks, vitalsErr == nil)

	candidates := make([]worktreeRemovalCandidate, 0, len(rows))
	for _, row := range rows {
		if cause := context.Cause(ctx); cause != nil {
			return worktreeRemovalPlan{}, cause
		}
		candidate := evidence.of(ctx, d, row, now, nil)
		candidate.volume = volumeOf[row.Path]
		candidates = append(candidates, candidate)
	}
	var reading []int
	for i := range candidates {
		if mayGo(candidates[i], volumes, now, d.worktreeSweepIdle()) {
			reading = append(reading, i)
		}
	}
	for done, i := range reading {
		if cause := context.Cause(ctx); cause != nil {
			return worktreeRemovalPlan{}, cause
		}
		if how.known != nil {
			if hold, found := how.known(rows[i], candidates[i].lastUse); found {
				candidates[i].holds = append(candidates[i].holds, hold)
				continue
			}
		}
		if how.progress != nil {
			how.progress(protocol.WorktreeRemovalPreviewProgress{Done: done, Total: len(reading), Path: rows[i].Path})
		}
		d.readWorktreeContents(ctx, rows[i], &candidates[i], volumes[candidates[i].volume], how)
		if how.read != nil {
			how.read(rows[i], candidates[i].holds)
		}
		pausepoint.At(pausepoint.WorktreeContentsRead)
	}
	return worktreeRemovalPlan{
		rows:      rows,
		states:    evidence.states,
		decisions: planWorktreeRemovals(candidates, volumes, now, d.worktreeSweepIdle()),
		disks:     vitals.Disks,
	}, nil
}

type worktreeEvidence struct {
	lane       gitLane
	states     map[string]git.WorktreeState
	listFailed map[string]error
	machine    machineWork
	work       map[string]attnWork
	workErr    error
	processes  []localProcess
	processErr error
}

func (d *Daemon) readWorktreeEvidence(ctx context.Context, rows []*store.Worktree, lane gitLane) worktreeEvidence {
	evidence := worktreeEvidence{
		lane:       lane,
		states:     map[string]git.WorktreeState{},
		listFailed: map[string]error{},
	}
	evidence.processes, evidence.processErr = localProcessPaths(localMachine())
	evidence.processes = slices.DeleteFunc(evidence.processes, func(process localProcess) bool { return process.gitFileWatcher })
	evidence.machine, evidence.workErr = d.workOnThisMachine(ctx)
	listed := map[string]bool{}
	for _, row := range rows {
		if listed[row.MainRepo] || evidence.listFailed[row.MainRepo] != nil {
			continue
		}
		states, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: lane}, func(runCtx context.Context, client *git.Client) ([]git.WorktreeState, error) {
			return client.ListWorktreeStates(runCtx, row.MainRepo)
		})
		if err != nil {
			evidence.listFailed[row.MainRepo] = err
			continue
		}
		listed[row.MainRepo] = true
		for _, state := range states {
			evidence.states[state.Path] = state
		}
	}
	evidence.work = evidence.machine.worktrees(rows, evidence.states)
	return evidence
}

func (e worktreeEvidence) of(ctx context.Context, d *Daemon, row *store.Worktree, now time.Time, ignore *checkoutLease) worktreeRemovalCandidate {
	root := localMachine().normalize(row.Path)
	candidate := worktreeRemovalCandidate{path: row.Path, measure: func() (int64, error) { return reclaimableBytes(ctx, row.Path) }}
	hold := func(status store.WorktreeSweepStatus, format string, args ...any) {
		candidate.holds = append(candidate.holds, worktreeHold{status: status, why: fmt.Sprintf(format, args...)})
	}
	var lastUse time.Time
	state, listed := e.states[row.Path]
	switch {
	case e.listFailed[row.MainRepo] != nil:
		hold(store.WorktreeSweepUnknown, "its repository could not be listed: %v", e.listFailed[row.MainRepo])
	case !listed:
		hold(store.WorktreeSweepUnknown, "git no longer lists it")
	case state.Prunable:
		hold(store.WorktreeSweepKeptStale, "git still lists it but the directory is gone")
	case state.Locked:
		hold(store.WorktreeSweepKeptInUse, "git reports it locked")
	case row.Pinned():
		hold(store.WorktreeSweepPinned, "kept forever by you")
	case state.Detached || state.Branch == "":
		hold(store.WorktreeSweepKeptDetached, "it is on no branch, so nothing could bring it back")
	}
	if live, seen := e.machine.liveIn(root); len(live) > 0 {
		hold(store.WorktreeSweepKeptLiveSession, "%s is running in it", strings.Join(live, ", "))
		if seen.After(lastUse) {
			lastUse = seen
		}
	}
	if claim := d.checkoutCoord.covering(checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch}, ignore); claim != "" {
		hold(store.WorktreeSweepKeptInUse, "%s", claim)
	}
	if unsettled := d.unsettledSaveAt(row); unsettled != "" {
		hold(store.WorktreeSweepUnknown, "%s", unsettled)
	}
	switch {
	case e.workErr != nil:
		hold(store.WorktreeSweepUnknown, "whether attn worked in it is unknown: %v", e.workErr)
	case row.Origin == "git" && !e.work[row.Path].worked:
		hold(store.WorktreeSweepKeptOutsideAttn, addedOutsideAttnReason)
	case e.work[row.Path].lastUse.After(lastUse):
		lastUse = e.work[row.Path].lastUse
	}
	busy := false
	switch {
	case e.processErr != nil:
		hold(store.WorktreeSweepUnknown, "the processes working in it could not be read: %v", e.processErr)
	default:
		for _, process := range e.processes {
			if process.worksInside(root) {
				busy = true
				hold(store.WorktreeSweepKeptInUse, "%s (pid %d) works inside it", process.Name, process.PID)
			}
		}
	}
	if listed && !state.Prunable {
		d.readWorktreeGitEvidence(ctx, e.lane, row.Path, busy || e.processErr != nil, now, hold, &lastUse)
	}
	candidate.lastUse = lastUse
	return candidate
}

type localProcess struct {
	machinevitals.ProcessPaths
	paths          []normalizedPath
	gitFileWatcher bool
}

func (p localProcess) worksInside(root normalizedPath) bool {
	return slices.ContainsFunc(p.paths, func(path normalizedPath) bool { return path.AtOrBelow(root) })
}

func localProcessPaths(local machine) ([]localProcess, error) {
	read, err := machinevitals.ReadProcessPaths()
	if err != nil {
		return nil, err
	}
	processes := make([]localProcess, len(read))
	for i, process := range read {
		paths := make([]normalizedPath, len(process.Paths))
		for j, path := range process.Paths {
			paths[j] = local.normalize(path)
		}
		processes[i] = localProcess{ProcessPaths: process, paths: paths, gitFileWatcher: isGitFileWatcher(process)}
	}
	return processes, nil
}

func isGitFileWatcher(process machinevitals.ProcessPaths) bool {
	if process.Name != "git" {
		return false
	}
	command, err := machinevitals.ReadProcessCommand(process.PID)
	return err == nil && len(command) > 1 && filepath.Base(command[0]) == "git" && command[1] == "fsmonitor--daemon"
}

func mayGo(candidate worktreeRemovalCandidate, volumes map[string]worktreeVolumeSpace, now time.Time, idleWindow time.Duration) bool {
	if len(candidate.holds) > 0 || candidate.lastUse.IsZero() {
		return false
	}
	idle := now.Sub(candidate.lastUse)
	space := volumes[candidate.volume]
	return idle >= idleWindow || (idle >= worktreeRecentUseFloor && space.known && space.free < worktreeLowSpace)
}

func (d *Daemon) readWorktreeGitEvidence(ctx context.Context, lane gitLane, path string, busy bool, now time.Time, hold func(store.WorktreeSweepStatus, string, ...any), lastUse *time.Time) {
	type reading struct {
		setup     git.WorktreeSetup
		committed time.Time
	}
	read, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: lane}, func(runCtx context.Context, client *git.Client) (reading, error) {
		setup, err := client.ReadWorktreeSetup(runCtx, path)
		if err != nil {
			return reading{}, err
		}
		committed, err := client.LastCommitTime(runCtx, path)
		return reading{setup: setup, committed: committed}, err
	})
	if err != nil {
		hold(store.WorktreeSweepUnknown, "what git records for it could not be read: %v", err)
		return
	}
	for _, at := range []time.Time{read.setup.AddedAt, read.setup.GitUsed, read.committed} {
		if at.After(*lastUse) {
			*lastUse = at
		}
	}
	if len(read.setup.Underway) > 0 {
		hold(store.WorktreeSweepKeptInUse, "git has %s under way in it", strings.Join(read.setup.Underway, ", "))
	}
	for _, lock := range slices.Sorted(maps.Keys(read.setup.Locks)) {
		if busy {
			hold(store.WorktreeSweepKeptInUse, "git holds %s in it", lock)
			continue
		}
		hold(store.WorktreeSweepKeptInUse, "a stale git lock, %s, left %s ago with no process inside; delete it to let the worktree go", lock, idleDays(now.Sub(read.setup.Locks[lock])))
	}
}

func (d *Daemon) readWorktreeContents(ctx context.Context, row *store.Worktree, candidate *worktreeRemovalCandidate, free worktreeVolumeSpace, how worktreeDecision) {
	type onDisk struct {
		git.Unsaved
		tip     string
		changed git.ChangedWork
	}
	read, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: how.lane}, func(runCtx context.Context, client *git.Client) (onDisk, error) {
		unsaved, err := client.UnsavedFiles(runCtx, candidate.path)
		if err != nil {
			return onDisk{}, err
		}
		read := onDisk{Unsaved: unsaved}
		if unsaved.Changed > 0 && how.dirty {
			if read.changed, err = client.ChangedWork(runCtx, candidate.path); err != nil {
				return onDisk{}, err
			}
			if read.Ignored, err = client.IgnoredEntries(runCtx, candidate.path); err != nil {
				return onDisk{}, err
			}
		}
		read.tip, err = client.GetHeadCommit(runCtx, candidate.path)
		return read, err
	})
	hold := func(status store.WorktreeSweepStatus, format string, args ...any) {
		candidate.holds = append(candidate.holds, worktreeHold{status: status, why: fmt.Sprintf(format, args...)})
	}
	switch {
	case err != nil:
		hold(store.WorktreeSweepUnknown, "what it holds could not be read: %v", err)
		return
	case read.Changed > 0 && !how.dirty:
		hold(store.WorktreeSweepKeptDirty, "%d unfinished change%s", read.Changed, plural(read.Changed, "", "s"))
		return
	case read.Changed > 0:
		if why := unfinishedChangesOverflow(read.changed, free); why != "" {
			hold(store.WorktreeSweepKeptDirty, "%s", why)
			return
		}
	}
	setup, failure := d.captureWorktreeSetup(ctx, row, d.setupPluginsOf(row), read.tip)
	var kept *keptCheckoutError
	switch {
	case failure != nil && errors.As(failure.err, &kept):
		hold(store.WorktreeSweepKeptUnsaveable, "%s", kept.why)
	case failure != nil:
		hold(store.WorktreeSweepUnknown, "%v", failure.err)
	default:
		rebuildable, err := d.rebuildablePaths(ctx, how.lane, row.MainRepo)
		if err != nil {
			hold(store.WorktreeSweepUnknown, "%v", err)
			return
		}
		why, err := d.unrecoverableIn(ctx, how.lane, row, read.Ignored.Kept, vouchedEntries(setup), rebuildable)
		switch {
		case err != nil:
			hold(store.WorktreeSweepUnknown, "%v", err)
		case why != "":
			hold(store.WorktreeSweepKeptUnsaveable, "%s", why)
		}
	}
}

// unfinishedChangesOverflow says why saving work to local Git would not fit on its volume: the
// snapshot must leave machinehealth.DiskFree free, and an unknown volume never takes one.
func unfinishedChangesOverflow(work git.ChangedWork, free worktreeVolumeSpace) string {
	bytes := uint64(max(work.Bytes(), 0))
	switch {
	case !free.known:
		return fmt.Sprintf("%d unfinished change%s, and free space on its volume is unknown, so they are not saved", len(work.Files), plural(len(work.Files), "", "s"))
	case free.free < machinehealth.DiskFree || free.free-machinehealth.DiskFree < bytes:
		return fmt.Sprintf("%d unfinished change%s (%s) would not fit in local Git above the %s its volume keeps free", len(work.Files), plural(len(work.Files), "", "s"), spaceGB(bytes), spaceGB(machinehealth.DiskFree))
	}
	return ""
}

type attnWork struct {
	worked  bool
	lastUse time.Time
}

func liveBranchOf(row *store.Worktree, states map[string]git.WorktreeState) string {
	if state, listed := states[row.Path]; listed {
		if state.Detached {
			return ""
		}
		if state.Branch != "" {
			return state.Branch
		}
	}
	return row.Branch
}

func (work machineWork) worktrees(rows []*store.Worktree, states map[string]git.WorktreeState) map[string]attnWork {
	local := localMachine()
	worked := make(map[string]attnWork, len(rows))
	roots := make([]normalizedPath, len(rows))
	repos := make([]normalizedPath, len(rows))
	branches := make([]string, len(rows))
	for i, row := range rows {
		roots[i], repos[i], branches[i] = local.normalize(row.Path), local.normalize(row.MainRepo), liveBranchOf(row, states)
	}
	for _, use := range work.uses {
		directory := local.normalize(use.directory)
		for i, row := range rows {
			if !directory.Empty() && directory.AtOrBelow(roots[i]) {
				seen := worked[row.Path]
				seen.worked = true
				if use.lastAt.After(seen.lastUse) {
					seen.lastUse = use.lastAt
				}
				worked[row.Path] = seen
			}
		}
	}
	for _, execution := range work.executions {
		for i, row := range rows {
			if normalizedWorktreeOwnsExecution(roots[i], repos[i], branches[i], execution) {
				seen := worked[row.Path]
				seen.worked = true
				worked[row.Path] = seen
			}
		}
	}
	return worked
}

func (d *Daemon) unsettledSaveAt(row *store.Worktree) string {
	saves, err := d.savedCheckoutsAt(row.MainRepo, row.Path)
	if err != nil {
		return fmt.Sprintf("what attn saved of it could not be read: %v", err)
	}
	for _, save := range saves {
		switch {
		case d.checkoutCoord.holdsLeftover(save.Generation):
			return "attn is still settling what the last daemon left of it"
		case save.Phase == store.SavedCheckoutRestoring:
			return "putting it back stopped partway, so it is yours to delete"
		}
	}
	return ""
}

func (work machineWork) liveIn(root normalizedPath) ([]string, time.Time) {
	var ids []string
	var lastSeen time.Time
	for _, session := range work.live {
		if !session.directory.AtOrBelow(root) {
			continue
		}
		ids = append(ids, session.id)
		if session.lastSeen.After(lastSeen) {
			lastSeen = session.lastSeen
		}
	}
	return ids, lastSeen
}

func worktreeVolumes(disks []machinevitals.Disk, read bool) (map[string]string, map[string]worktreeVolumeSpace) {
	volumeOf := map[string]string{}
	volumes := make(map[string]worktreeVolumeSpace, len(disks))
	if !read {
		return volumeOf, volumes
	}
	for _, disk := range disks {
		volumes[disk.Path] = worktreeVolumeSpace{free: disk.Free, known: true}
		for _, folder := range disk.Folders {
			volumeOf[folder] = disk.Path
		}
	}
	return volumeOf, volumes
}

func reclaimableBytes(ctx context.Context, root string) (int64, error) {
	type inode struct{ dev, ino uint64 }
	links := map[inode]uint64{}
	var total int64
	err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
		if cause := context.Cause(ctx); cause != nil {
			return cause
		}
		if err != nil {
			if path == root {
				return err
			}
			return nil
		}
		info, err := os.Lstat(path)
		if err != nil {
			return nil
		}
		st, ok := info.Sys().(*syscall.Stat_t)
		if !ok {
			return nil
		}
		blocks := int64(st.Blocks) * 512
		if info.IsDir() || st.Nlink <= 1 {
			total += blocks
			return nil
		}
		key := inode{uint64(st.Dev), uint64(st.Ino)}
		links[key]++
		if links[key] == uint64(st.Nlink) {
			total += blocks
		}
		return nil
	})
	return total, err
}

func (d *Daemon) handleWorktreeRemovalPreview(call socketCall, _ *protocol.WorktreeRemovalPreviewMessage) {
	ctx, conn, caller, callerProfile := call.ctx, call.conn, call.caller, call.profile
	profile := callerProfile
	if profile == "" && caller != "" {
		profile, _ = d.store.SessionProfileID(caller)
	}
	ctx, cancel := d.connectionContext(ctx, conn)
	defer cancel()
	encoder := json.NewEncoder(conn)
	preview, err := d.previewWorktreeRemovals(ctx, d.clock.Wall(), d.worktreeAccessFor(ctx, profile), func(progress protocol.WorktreeRemovalPreviewProgress) {
		_ = encoder.Encode(protocol.Response{Ok: true, WorktreeRemovalPreviewProgress: &progress})
	})
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = encoder.Encode(protocol.Response{Ok: true, WorktreeRemovalPreview: &preview})
}
