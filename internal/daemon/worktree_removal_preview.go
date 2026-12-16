package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const addedOutsideAttnReason = "git lists it but no attn session or seed ever worked in it, so it stays until you remove it"

func (d *Daemon) previewWorktreeRemovals(ctx context.Context, now time.Time, progress func(protocol.WorktreeRemovalPreviewProgress)) (protocol.WorktreeRemovalPreview, error) {
	local := localMachine()
	rows := d.store.ListWorktrees()
	processes, processErr := localProcessPaths(local)
	processes = slices.DeleteFunc(processes, func(process localProcess) bool { return process.gitFileWatcher })
	machineWork, workErr := d.workOnThisMachine(ctx)

	states := map[string]git.WorktreeState{}
	listedRepos := map[string]bool{}
	listFailed := map[string]error{}
	var roots []string
	for _, row := range rows {
		if listedRepos[row.MainRepo] || listFailed[row.MainRepo] != nil {
			continue
		}
		listed, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(runCtx context.Context, client *git.Client) ([]git.WorktreeState, error) {
			return client.ListWorktreeStates(runCtx, row.MainRepo)
		})
		if err != nil {
			listFailed[row.MainRepo] = err
			continue
		}
		listedRepos[row.MainRepo] = true
		for _, state := range listed {
			states[state.Path] = state
		}
	}
	work := machineWork.worktrees(rows, states)
	for _, row := range rows {
		roots = append(roots, row.Path)
	}
	vitals, vitalsErr := d.vitals.Read(ctx, roots, true)
	volumeOf, volumes := worktreeVolumes(local, roots, vitals.Disks, vitalsErr == nil)

	candidates := make([]worktreeRemovalCandidate, 0, len(rows))
	for _, row := range rows {
		if cause := context.Cause(ctx); cause != nil {
			return protocol.WorktreeRemovalPreview{}, cause
		}
		root := local.normalize(row.Path)
		candidate := worktreeRemovalCandidate{path: row.Path, volume: volumeOf[row.Path], measure: func() (int64, error) { return reclaimableBytes(ctx, row.Path) }}
		hold := func(format string, args ...any) {
			candidate.holds = append(candidate.holds, fmt.Sprintf(format, args...))
		}
		state, listed := states[row.Path]
		var lastUse time.Time
		switch {
		case listFailed[row.MainRepo] != nil:
			hold("its repository could not be listed: %v", listFailed[row.MainRepo])
		case !listed:
			hold("git no longer lists it")
		case state.Prunable:
			hold("git still lists it but the directory is gone")
		case state.Locked:
			hold("git reports it locked")
		case row.Pinned():
			hold("kept forever by you")
		case state.Detached || state.Branch == "":
			hold("it is on no branch, so nothing could bring it back")
		}
		if live, seen := machineWork.liveIn(root); len(live) > 0 {
			hold("%s is running in it", strings.Join(live, ", "))
			if seen.After(lastUse) {
				lastUse = seen
			}
		}
		if claim := d.worktreeClaims.covering(row.Path); claim != "" {
			hold("%s", claim)
		}
		if unsettled := d.unsettledSaveAt(row); unsettled != "" {
			hold("%s", unsettled)
		}
		switch {
		case workErr != nil:
			hold("whether attn worked in it is unknown: %v", workErr)
		case row.Origin == "git" && !work[row.Path].worked:
			hold(addedOutsideAttnReason)
		case work[row.Path].lastUse.After(lastUse):
			lastUse = work[row.Path].lastUse
		}
		busy := false
		switch {
		case processErr != nil:
			hold("the processes working in it could not be read: %v", processErr)
		default:
			for _, process := range processes {
				if process.worksInside(root) {
					busy = true
					hold("%s (pid %d) works inside it", process.Name, process.PID)
				}
			}
		}
		if listed && !state.Prunable {
			d.readWorktreeGitEvidence(ctx, row.Path, busy || processErr != nil, now, hold, &lastUse)
		}
		candidate.lastUse = lastUse
		candidates = append(candidates, candidate)
	}
	var reading []int
	for i := range candidates {
		if mayGo(candidates[i], volumes, now, worktreeSweepIdle()) {
			reading = append(reading, i)
		}
	}
	for done, i := range reading {
		if cause := context.Cause(ctx); cause != nil {
			return protocol.WorktreeRemovalPreview{}, cause
		}
		progress(protocol.WorktreeRemovalPreviewProgress{Done: done, Total: len(reading), Path: rows[i].Path})
		d.readWorktreeContents(ctx, rows[i], &candidates[i])
	}

	decisions := planWorktreeRemovals(candidates, volumes, now, worktreeSweepIdle())
	preview := protocol.WorktreeRemovalPreview{
		Decisions:       make([]protocol.WorktreeRemovalDecision, 0, len(decisions)),
		Volumes:         []protocol.WorktreeRemovalVolume{},
		IdleDays:        int(worktreeSweepIdle().Hours() / 24),
		RecentFloorDays: int(worktreeRecentUseFloor.Hours() / 24),
		LowSpaceBytes:   int(worktreeLowSpace),
	}
	for i, decision := range decisions {
		branch := liveBranchOf(rows[i], states)
		out := protocol.WorktreeRemovalDecision{
			Path:     decision.path,
			MainRepo: rows[i].MainRepo,
			Branch:   protocol.Ptr(branch),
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
	for _, disk := range vitals.Disks {
		preview.Volumes = append(preview.Volumes, protocol.WorktreeRemovalVolume{Path: disk.Path, FreeBytes: int(disk.Free)})
	}
	return preview, nil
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

func (d *Daemon) readWorktreeGitEvidence(ctx context.Context, path string, busy bool, now time.Time, hold func(string, ...any), lastUse *time.Time) {
	type reading struct {
		setup     git.WorktreeSetup
		committed time.Time
	}
	read, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(runCtx context.Context, client *git.Client) (reading, error) {
		setup, err := client.ReadWorktreeSetup(runCtx, path)
		if err != nil {
			return reading{}, err
		}
		committed, err := client.LastCommitTime(runCtx, path)
		return reading{setup: setup, committed: committed}, err
	})
	if err != nil {
		hold("what git records for it could not be read: %v", err)
		return
	}
	for _, at := range []time.Time{read.setup.AddedAt, read.setup.GitUsed, read.committed} {
		if at.After(*lastUse) {
			*lastUse = at
		}
	}
	if len(read.setup.Underway) > 0 {
		hold("git has %s under way in it", strings.Join(read.setup.Underway, ", "))
	}
	for _, lock := range slices.Sorted(maps.Keys(read.setup.Locks)) {
		if busy {
			hold("git holds %s in it", lock)
			continue
		}
		hold("a stale git lock, %s, left %s ago with no process inside; delete it to let the worktree go", lock, idleDays(now.Sub(read.setup.Locks[lock])))
	}
}

func (d *Daemon) readWorktreeContents(ctx context.Context, row *store.Worktree, candidate *worktreeRemovalCandidate) {
	type onDisk struct {
		git.Unsaved
		tip string
	}
	read, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(runCtx context.Context, client *git.Client) (onDisk, error) {
		unsaved, err := client.UnsavedFiles(runCtx, candidate.path)
		if err != nil {
			return onDisk{}, err
		}
		tip, err := client.GetHeadCommit(runCtx, candidate.path)
		return onDisk{Unsaved: unsaved, tip: tip}, err
	})
	hold := func(format string, args ...any) {
		candidate.holds = append(candidate.holds, fmt.Sprintf(format, args...))
	}
	switch {
	case err != nil:
		hold("what it holds could not be read: %v", err)
		return
	case read.Changed > 0:
		hold("%d unfinished change%s", read.Changed, plural(read.Changed, "", "s"))
		return
	}
	setup, failure := d.captureWorktreeSetup(ctx, row, d.setupPluginsOf(row), read.tip)
	var kept *keptCheckoutError
	switch {
	case failure != nil && errors.As(failure.err, &kept):
		hold("%s", kept.why)
	case failure != nil:
		hold("%v", failure.err)
	default:
		if ignored := git.SortIgnored(candidate.path, read.Ignored.Kept, vouchedEntries(setup)).Kept; len(ignored) > 0 {
			hold("ignored %s may hold files no build or plugin recreates", keptIgnoredSummary(ignored))
		}
	}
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
		case d.leftoverSaves.holds(save.Generation):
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

func worktreeVolumes(local machine, roots []string, disks []machinevitals.Disk, read bool) (map[string]string, map[string]worktreeVolumeSpace) {
	volumeOf := make(map[string]string, len(roots))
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
	for _, root := range roots {
		if _, found := volumeOf[root]; found {
			continue
		}
		longest := ""
		for _, disk := range disks {
			if len(disk.Folders) == 0 && local.normalize(root).AtOrBelow(local.normalize(disk.Path)) && len(disk.Path) > len(longest) {
				longest = disk.Path
			}
		}
		if longest != "" {
			volumeOf[root] = longest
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

func (d *Daemon) handleWorktreeRemovalPreview(ctx context.Context, conn net.Conn, _ *protocol.WorktreeRemovalPreviewMessage) {
	ctx, cancel := d.connectionContext(ctx, conn)
	defer cancel()
	encoder := json.NewEncoder(conn)
	preview, err := d.previewWorktreeRemovals(ctx, time.Now(), func(progress protocol.WorktreeRemovalPreviewProgress) {
		_ = encoder.Encode(protocol.Response{Ok: true, WorktreeRemovalPreviewProgress: &progress})
	})
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = encoder.Encode(protocol.Response{Ok: true, WorktreeRemovalPreview: &preview})
}
