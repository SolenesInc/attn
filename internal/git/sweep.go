package git

import (
	"context"
	"errors"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

type WorktreeState struct {
	Path     string
	Branch   string
	HeadSHA  string
	Detached bool
	Locked   bool
	Prunable bool
}

func (c *Client) ListWorktreeStates(ctx context.Context, repoDir string) ([]WorktreeState, error) {
	out, err := c.Output(ctx, OpWorktree, repoDir, "worktree", "list", "--porcelain")
	if err != nil {
		return nil, err
	}

	var states []WorktreeState
	var current WorktreeState
	flush := func() {
		if current.Path != "" {
			states = append(states, current)
		}
		current = WorktreeState{}
	}
	for _, line := range strings.Split(string(out), "\n") {
		line = strings.TrimRight(line, "\r")
		switch {
		case strings.HasPrefix(line, "worktree "):
			flush()
			current.Path = CanonicalizePath(strings.TrimPrefix(line, "worktree "))
		case strings.HasPrefix(line, "HEAD "):
			current.HeadSHA = strings.TrimSpace(strings.TrimPrefix(line, "HEAD "))
		case strings.HasPrefix(line, "branch refs/heads/"):
			current.Branch = strings.TrimPrefix(line, "branch refs/heads/")
		case line == "detached":
			current.Detached = true
		case line == "prunable" || strings.HasPrefix(line, "prunable "):
			current.Prunable = true
		case line == "locked" || strings.HasPrefix(line, "locked "):
			current.Locked = true
		}
	}
	flush()
	return states, nil
}

func (c *Client) WorktreeDirtyCount(ctx context.Context, path string) (int, error) {
	out, err := c.Output(ctx, OpStatus, CanonicalizePath(path), "status", "--porcelain", "--untracked-files=all")
	if err != nil {
		return 0, err
	}
	trimmed := strings.TrimSpace(string(out))
	if trimmed == "" {
		return 0, nil
	}
	return len(strings.Split(trimmed, "\n")), nil
}

// Unsaved is what a worktree holds beyond its commits: changed or untracked entries, and, when there are none, its
// ignored entries sorted by SortIgnored.
type Unsaved struct {
	Changed int
	Ignored IgnoredEntries
}

// UnsavedFiles reads what a worktree holds beyond its commits, listing an untracked or ignored directory once.
func (c *Client) UnsavedFiles(ctx context.Context, path string) (Unsaved, error) {
	root := CanonicalizePath(path)
	status, err := c.outputWithEnv(ctx, OpStatus, root, map[string]string{"GIT_OPTIONAL_LOCKS": "0"}, nil, "status", "--porcelain", "--untracked-files=normal")
	if err != nil {
		return Unsaved{}, err
	}
	var unsaved Unsaved
	for _, line := range strings.Split(strings.TrimRight(string(status), "\n"), "\n") {
		if line != "" {
			unsaved.Changed++
		}
	}
	if unsaved.Changed > 0 {
		return unsaved, nil
	}
	unsaved.Ignored, err = c.IgnoredEntries(ctx, root)
	return unsaved, err
}

// IgnoredEntries lists a worktree's ignored entries, an ignored directory once, sorted by SortIgnored.
func (c *Client) IgnoredEntries(ctx context.Context, path string) (IgnoredEntries, error) {
	root := CanonicalizePath(path)
	ignored, err := c.Output(ctx, OpStatus, root, "ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z")
	if err != nil {
		return IgnoredEntries{}, err
	}
	return SortIgnored(root, splitNUL(ignored), nil), nil
}

// WorktreeSetup is what a linked worktree's own Git directory says without changing anything: when the worktree was
// added, when Git last wrote its index or HEAD or logged a move of HEAD, which Git operations are under way in it, and since when each
// of its locks has been held.
type WorktreeSetup struct {
	AddedAt  time.Time
	GitUsed  time.Time
	Underway []string
	Locks    map[string]time.Time
}

// ReadWorktreeSetup reads the Git directory of the linked worktree at path.
func (c *Client) ReadWorktreeSetup(ctx context.Context, path string) (WorktreeSetup, error) {
	out, err := c.Output(ctx, OpMetadata, CanonicalizePath(path), "rev-parse", "--absolute-git-dir")
	if err != nil {
		return WorktreeSetup{}, err
	}
	gitDir := strings.TrimSpace(string(out))
	var setup WorktreeSetup
	if info, err := os.Stat(filepath.Join(gitDir, "commondir")); err == nil {
		setup.AddedAt = info.ModTime()
	}
	setup.GitUsed = lastReflogTime(filepath.Join(gitDir, "logs", "HEAD"))
	for _, written := range []string{"index", "HEAD"} {
		if info, err := os.Stat(filepath.Join(gitDir, written)); err == nil && info.ModTime().After(setup.GitUsed) {
			setup.GitUsed = info.ModTime()
		}
	}
	for _, marker := range gitOperationMarkers {
		if _, err := os.Lstat(filepath.Join(gitDir, marker)); err == nil {
			setup.Underway = append(setup.Underway, marker)
		}
	}
	for _, lock := range []string{"index.lock", "HEAD.lock"} {
		if info, err := os.Lstat(filepath.Join(gitDir, lock)); err == nil {
			if setup.Locks == nil {
				setup.Locks = map[string]time.Time{}
			}
			setup.Locks[lock] = info.ModTime()
		}
	}
	return setup, nil
}

func lastReflogTime(path string) time.Time {
	content, err := os.ReadFile(path)
	if err != nil {
		return time.Time{}
	}
	log := strings.TrimRight(string(content), "\n")
	entry, _, _ := strings.Cut(log[strings.LastIndexByte(log, '\n')+1:], "\t")
	fields := strings.Fields(entry)
	if len(fields) < 2 {
		return time.Time{}
	}
	seconds, err := strconv.ParseInt(fields[len(fields)-2], 10, 64)
	if err != nil {
		return time.Time{}
	}
	return time.Unix(seconds, 0)
}

func (c *Client) IsAncestor(ctx context.Context, repoDir, commit, base string) (bool, error) {
	if commit == "" || base == "" {
		return false, nil
	}
	err := c.NoOutput(ctx, OpMetadata, repoDir, "merge-base", "--is-ancestor", commit, base)
	if cause := context.Cause(ctx); cause != nil {
		return false, cause
	}
	if err == nil {
		return true, nil
	}
	var exitErr *exec.ExitError
	if errors.As(err, &exitErr) && exitErr.ExitCode() == 1 {
		return false, nil
	}
	return false, err
}

func (c *Client) CommitsAhead(ctx context.Context, repoDir, base, ref string) (int, error) {
	out, err := c.Output(ctx, OpMetadata, repoDir, "rev-list", "--count", base+".."+ref)
	if err != nil {
		return 0, err
	}
	return strconv.Atoi(strings.TrimSpace(string(out)))
}

func (c *Client) TreeHashesOnHistory(ctx context.Context, repoDir, base string) (map[string]bool, error) {
	out, err := c.Output(ctx, OpMetadata, repoDir, "rev-list", "--format=%T", base)
	if err != nil {
		return nil, err
	}
	hashes := make(map[string]bool)
	for _, line := range strings.Split(string(out), "\n") {
		line = strings.TrimSpace(line)
		if line == "" || strings.HasPrefix(line, "commit ") {
			continue
		}
		hashes[line] = true
	}
	return hashes, nil
}

func (c *Client) TreeHash(ctx context.Context, repoDir, ref string) (string, error) {
	out, err := c.Output(ctx, OpMetadata, repoDir, "rev-parse", ref+"^{tree}")
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(string(out)), nil
}

func (c *Client) StashCountsByBranch(ctx context.Context, repoDir string) (map[string]int, error) {
	out, err := c.Output(ctx, OpMetadata, repoDir, "stash", "list", "--format=%gs")
	if err != nil {
		return nil, err
	}
	counts := make(map[string]int)
	for _, line := range strings.Split(string(out), "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		rest := strings.TrimPrefix(line, "WIP ")
		if !strings.HasPrefix(rest, "On ") && !strings.HasPrefix(rest, "on ") {
			continue
		}
		rest = rest[3:]
		branch, _, found := strings.Cut(rest, ":")
		if !found {
			continue
		}
		branch = strings.TrimSpace(branch)
		if branch != "" {
			counts[branch]++
		}
	}
	return counts, nil
}

func (c *Client) LastCommitTime(ctx context.Context, dir string) (time.Time, error) {
	out, err := c.Output(ctx, OpMetadata, dir, "log", "-1", "--format=%cI")
	if err != nil {
		return time.Time{}, err
	}
	return time.Parse(time.RFC3339, strings.TrimSpace(string(out)))
}

var idleWalkSkipDirs = map[string]bool{
	".git":         true,
	"node_modules": true,
	"target":       true,
	"dist":         true,
	"build":        true,
	"vendor":       true,
	".next":        true,
	".venv":        true,
	"__pycache__":  true,
}

func NewestTreeModTimeContext(ctx context.Context, path string) (time.Time, error) {
	newest := time.Time{}
	err := filepath.WalkDir(path, func(name string, entry fs.DirEntry, err error) error {
		if cause := context.Cause(ctx); cause != nil {
			return cause
		}
		if err != nil {
			if name == path {
				return err
			}
			return nil
		}
		if entry.IsDir() {
			if name != path && idleWalkSkipDirs[entry.Name()] {
				return filepath.SkipDir
			}
			return nil
		}
		info, err := entry.Info()
		if err != nil {
			return nil
		}
		if info.ModTime().After(newest) {
			newest = info.ModTime()
		}
		return nil
	})
	if err != nil {
		return time.Time{}, err
	}
	if newest.IsZero() {
		if info, statErr := os.Stat(path); statErr == nil {
			newest = info.ModTime()
		}
	}
	return newest, nil
}

// StopFileWatcher stops the fsmonitor daemon Git runs for the worktree at path.
func (c *Client) StopFileWatcher(ctx context.Context, path string) error {
	_, err := c.Output(ctx, OpWorktree, path, "fsmonitor--daemon", "stop")
	return err
}
