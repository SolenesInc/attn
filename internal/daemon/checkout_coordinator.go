package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/store"
)

type checkoutLeaseKind uint8

const (
	checkoutLeaseShared checkoutLeaseKind = iota + 1
	checkoutLeaseCreating
	checkoutLeaseRemoving
	checkoutLeaseRestoring
	checkoutLeaseDiscarding
	checkoutLeaseSettling
)

func (k checkoutLeaseKind) exclusive() bool {
	return k != checkoutLeaseShared
}

func (k checkoutLeaseKind) doing() string {
	switch k {
	case checkoutLeaseShared:
		return "a session is starting in it now"
	case checkoutLeaseCreating:
		return "attn is creating it now"
	case checkoutLeaseRemoving:
		return "attn is removing it now"
	case checkoutLeaseRestoring:
		return "attn is putting it back now"
	case checkoutLeaseDiscarding:
		return "attn is discarding what it saved of it now"
	case checkoutLeaseSettling:
		return "attn is settling what the last daemon left of it now"
	default:
		return ""
	}
}

type checkoutKey struct {
	path      string
	extraPath string
	mainRepo  string
	branch    string
}

func normalizeCheckoutKey(key checkoutKey) checkoutKey {
	if path := strings.TrimSpace(key.path); path != "" {
		key.path = localMachine().canonicalize(path).path
	}
	if extraPath := strings.TrimSpace(key.extraPath); extraPath != "" {
		key.extraPath = localMachine().canonicalize(extraPath).path
	}
	if key.extraPath == key.path {
		key.extraPath = ""
	}
	if repo := strings.TrimSpace(key.mainRepo); repo != "" {
		key.mainRepo = localMachine().canonicalize(repo).path
	}
	key.branch = strings.TrimSpace(key.branch)
	return key
}

func (k checkoutKey) merge(other checkoutKey) checkoutKey {
	other = normalizeCheckoutKey(other)
	out := k
	if other.path != "" && other.path != out.path {
		if other.path == out.extraPath {
			out.path, out.extraPath = out.extraPath, out.path
		} else {
			if out.path != "" && out.extraPath == "" {
				out.extraPath = out.path
			}
			out.path = other.path
		}
	}
	if other.extraPath != "" && other.extraPath != out.path {
		out.extraPath = other.extraPath
	}
	if other.mainRepo != "" {
		out.mainRepo = other.mainRepo
	}
	if other.branch != "" {
		out.branch = other.branch
	}
	return out
}

func (k checkoutKey) coversPath(dir string) (string, bool) {
	if pathAtOrBelow(dir, k.path) {
		return k.path, true
	}
	if pathAtOrBelow(dir, k.extraPath) {
		return k.extraPath, true
	}
	return "", false
}

func pathsConflict(a, b string) bool {
	return a != "" && b != "" && (pathAtOrBelow(a, b) || pathAtOrBelow(b, a))
}

func (k checkoutKey) conflicts(other checkoutKey) bool {
	if pathsConflict(k.path, other.path) ||
		pathsConflict(k.path, other.extraPath) ||
		pathsConflict(k.extraPath, other.path) ||
		pathsConflict(k.extraPath, other.extraPath) {
		return true
	}
	return k.mainRepo != "" && k.branch != "" && k.mainRepo == other.mainRepo && k.branch == other.branch
}

type checkoutLease struct {
	coord           *checkoutCoordinator
	key             checkoutKey
	kind            checkoutLeaseKind
	settlingRestore bool
	done            chan struct{}
	released        bool
	once            sync.Once
}

func (l *checkoutLease) activeExclusiveCovering(target checkoutKey) bool {
	if l == nil || l.coord == nil {
		return false
	}
	target = normalizeCheckoutKey(target)
	if target.path == "" && (target.mainRepo == "" || target.branch == "") {
		return false
	}
	l.coord.mu.Lock()
	defer l.coord.mu.Unlock()
	if l.released || !l.kind.exclusive() {
		return false
	}
	if target.path != "" {
		if _, ok := l.key.coversPath(target.path); !ok {
			return false
		}
	}
	if target.extraPath != "" {
		if _, ok := l.key.coversPath(target.extraPath); !ok {
			return false
		}
	}
	if target.mainRepo != "" && target.branch != "" {
		if l.key.mainRepo != target.mainRepo || l.key.branch != target.branch {
			return false
		}
	}
	return true
}

func (l *checkoutLease) release() {
	if l == nil {
		return
	}
	l.once.Do(func() {
		l.coord.mu.Lock()
		if !l.released {
			l.released = true
			l.coord.removeLeaseLocked(l)
			close(l.done)
		}
		l.coord.mu.Unlock()
	})
}

func (l *checkoutLease) setKind(kind checkoutLeaseKind) {
	if l == nil {
		return
	}
	l.coord.mu.Lock()
	if !l.released {
		l.kind = kind
	}
	l.coord.mu.Unlock()
}

func (l *checkoutLease) expand(ctx context.Context, next checkoutKey) (waited bool, err error) {
	if l == nil {
		return false, nil
	}
	c := l.coord
	c.mu.Lock()
	if l.released {
		c.mu.Unlock()
		return false, nil
	}
	expanded := l.key.merge(next)
	if expanded == l.key {
		c.mu.Unlock()
		return false, nil
	}
	blocker := c.findExclusiveBlockerLocked(expanded, l)
	if blocker == nil {
		l.key = expanded
		c.mu.Unlock()
		return false, nil
	}
	c.removeLeaseLocked(l)
	oldDone := l.done
	l.released = true
	c.mu.Unlock()
	close(oldDone)

	waited = true
	for {
		pausepoint.At(pausepoint.WorktreeClaimAwaited)
		select {
		case <-blocker:
		case <-ctx.Done():
			return waited, context.Cause(ctx)
		}
		c.mu.Lock()
		blocker = c.findExclusiveBlockerLocked(expanded, nil)
		if blocker == nil {
			l.key = expanded
			l.done = make(chan struct{})
			l.released = false
			c.leases = append(c.leases, l)
			c.mu.Unlock()
			return waited, nil
		}
		c.mu.Unlock()
	}
}

type checkoutCoordinator struct {
	mu        sync.Mutex
	leases    []*checkoutLease
	leftovers map[string]store.SavedCheckout
}

func (c *checkoutCoordinator) removeLeaseLocked(target *checkoutLease) {
	c.leases = slices.DeleteFunc(c.leases, func(item *checkoutLease) bool { return item == target })
}

func (c *checkoutCoordinator) findExclusiveBlockerLocked(key checkoutKey, ignore *checkoutLease) <-chan struct{} {
	for _, held := range c.leases {
		if held == ignore {
			continue
		}
		if held.key.conflicts(key) {
			return held.done
		}
	}
	return nil
}

func (c *checkoutCoordinator) acquireExclusive(ctx context.Context, key checkoutKey, kind checkoutLeaseKind) (*checkoutLease, error) {
	return c.acquireExclusiveOpts(ctx, key, kind, false)
}

func (c *checkoutCoordinator) acquireSettling(ctx context.Context, row store.SavedCheckout) (*checkoutLease, error) {
	return c.acquireExclusiveOpts(ctx, checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch}, checkoutLeaseSettling, row.Phase == store.SavedCheckoutRestoring)
}

func (c *checkoutCoordinator) acquireExclusiveOpts(ctx context.Context, key checkoutKey, kind checkoutLeaseKind, settlingRestore bool) (*checkoutLease, error) {
	key = normalizeCheckoutKey(key)
	for {
		c.mu.Lock()
		blocker := c.findExclusiveBlockerLocked(key, nil)
		if blocker == nil {
			lease := &checkoutLease{coord: c, key: key, kind: kind, settlingRestore: settlingRestore, done: make(chan struct{})}
			c.leases = append(c.leases, lease)
			c.mu.Unlock()
			return lease, nil
		}
		c.mu.Unlock()
		pausepoint.At(pausepoint.WorktreeClaimAwaited)
		select {
		case <-blocker:
		case <-ctx.Done():
			return nil, context.Cause(ctx)
		}
	}
}

func (c *checkoutCoordinator) acquireShared(ctx context.Context, key checkoutKey) (*checkoutLease, error) {
	key = normalizeCheckoutKey(key)
	if key.path == "" && (key.mainRepo == "" || key.branch == "") {
		return nil, nil
	}
	for {
		c.mu.Lock()
		var blocker <-chan struct{}
		var blockerKind checkoutLeaseKind
		var removingRoot string
		var settlingRoot string
		for _, held := range c.leases {
			if !held.kind.exclusive() || !held.key.conflicts(key) {
				continue
			}
			if held.kind == checkoutLeaseRemoving {
				if root, ok := held.key.coversPath(key.path); ok {
					removingRoot = root
				} else {
					removingRoot = held.key.path
				}
				break
			}
			if held.kind == checkoutLeaseSettling && !held.settlingRestore {
				if root, ok := held.key.coversPath(key.path); ok {
					settlingRoot = root
				} else {
					settlingRoot = held.key.path
				}
				break
			}
			blocker = held.done
			blockerKind = held.kind
			break
		}
		if removingRoot != "" {
			c.mu.Unlock()
			return nil, &unfinishedCheckoutError{fmt.Sprintf("removing %s has not finished; if no delete is still running, delete the worktree again to finish it", removingRoot)}
		}
		if settlingRoot != "" {
			c.mu.Unlock()
			return nil, &unfinishedCheckoutError{fmt.Sprintf("attn is still settling what the last daemon left of %s; try again shortly", settlingRoot)}
		}
		if blocker == nil {
			lease := &checkoutLease{coord: c, key: key, kind: checkoutLeaseShared, done: make(chan struct{})}
			c.leases = append(c.leases, lease)
			c.mu.Unlock()
			return lease, nil
		}
		c.mu.Unlock()
		if blockerKind == checkoutLeaseRestoring || blockerKind == checkoutLeaseSettling {
			pausepoint.At(pausepoint.WorktreeReturnAwaited)
		}
		select {
		case <-blocker:
		case <-ctx.Done():
			return nil, context.Cause(ctx)
		}
	}
}

func (c *checkoutCoordinator) coveringRestore(dir string) <-chan struct{} {
	dir = localMachine().canonicalize(dir).path
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, held := range c.leases {
		if _, ok := held.key.coversPath(dir); ok && (held.kind == checkoutLeaseRestoring || (held.kind == checkoutLeaseSettling && held.settlingRestore)) {
			return held.done
		}
	}
	return nil
}

func (c *checkoutCoordinator) coveringSettling(key checkoutKey) (<-chan struct{}, string) {
	key = normalizeCheckoutKey(key)
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, held := range c.leases {
		if held.kind != checkoutLeaseSettling || !held.key.conflicts(key) {
			continue
		}
		if root, ok := held.key.coversPath(key.path); ok {
			return held.done, root
		}
		return held.done, held.key.path
	}
	return nil, ""
}

func (c *checkoutCoordinator) coveringRemoving(key checkoutKey) string {
	key = normalizeCheckoutKey(key)
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, held := range c.leases {
		if held.kind != checkoutLeaseRemoving || !held.key.conflicts(key) {
			continue
		}
		if root, ok := held.key.coversPath(key.path); ok {
			return root
		}
		return held.key.path
	}
	return ""
}

func (c *checkoutCoordinator) covering(key checkoutKey, ignore *checkoutLease) string {
	key = normalizeCheckoutKey(key)
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, held := range c.leases {
		if held != ignore && held.key.conflicts(key) {
			return held.kind.doing()
		}
	}
	return ""
}

func (c *checkoutCoordinator) awaitRestore(ctx context.Context, key checkoutKey) error {
	key = normalizeCheckoutKey(key)
	for {
		c.mu.Lock()
		var done <-chan struct{}
		var kind checkoutLeaseKind
		for _, held := range c.leases {
			if held.key.conflicts(key) && (held.kind == checkoutLeaseRestoring || (held.kind == checkoutLeaseSettling && held.settlingRestore) || held.kind == checkoutLeaseCreating) {
				done = held.done
				kind = held.kind
				break
			}
		}
		c.mu.Unlock()
		if done == nil {
			return nil
		}
		if kind == checkoutLeaseRestoring || kind == checkoutLeaseSettling {
			pausepoint.At(pausepoint.WorktreeReturnAwaited)
		}
		select {
		case <-done:
		case <-ctx.Done():
			return context.Cause(ctx)
		}
	}
}

func (c *checkoutCoordinator) claimLeftovers(rows []store.SavedCheckout) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.leftovers = make(map[string]store.SavedCheckout, len(rows))
	for _, row := range rows {
		c.leftovers[row.Generation] = row
	}
}

func (c *checkoutCoordinator) holdsLeftover(generation string) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	_, ok := c.leftovers[generation]
	return ok
}

func (c *checkoutCoordinator) leftoverSettled(generation string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	delete(c.leftovers, generation)
}

func pathAtOrBelow(dir, root string) bool {
	if dir == "" || root == "" {
		return false
	}
	if dir == root {
		return true
	}
	if root == string(os.PathSeparator) {
		return strings.HasPrefix(dir, root)
	}
	return strings.HasPrefix(dir, root+string(os.PathSeparator))
}

var errCheckoutLeaseRequired = errors.New("checkout mutation requires an active exclusive checkout lease")

func (d *Daemon) runCheckoutMutation(ctx context.Context, lease *checkoutLease, target checkoutKey, task gitTask, fn func(context.Context, *git.Client) error) error {
	if !lease.activeExclusiveCovering(target) {
		return errCheckoutLeaseRequired
	}
	return d.gitExecution().Run(ctx, task, fn)
}

func checkoutMutationValue[T any](ctx context.Context, d *Daemon, lease *checkoutLease, target checkoutKey, task gitTask, fn func(context.Context, *git.Client) (T, error)) (T, error) {
	var zero T
	if !lease.activeExclusiveCovering(target) {
		return zero, errCheckoutLeaseRequired
	}
	return gitValue(ctx, d.gitExecution(), task, fn)
}

func (d *Daemon) checkoutKeyForPath(path string) checkoutKey {
	canon := localMachine().canonicalize(strings.TrimSpace(path)).path
	key := checkoutKey{path: canon}
	if canon == "" || d.store == nil {
		return key
	}
	if wt := d.store.GetWorktree(canon); wt != nil {
		key.mainRepo, key.branch = wt.MainRepo, wt.Branch
		return key
	}
	bestLen := 0
	for _, wt := range d.store.ListWorktrees() {
		root := localMachine().canonicalize(wt.Path).path
		if len(root) > bestLen && pathAtOrBelow(canon, root) {
			bestLen = len(root)
			key.mainRepo, key.branch = wt.MainRepo, wt.Branch
		}
	}
	if bestLen > 0 {
		return key
	}
	if rows, err := d.store.SavedCheckoutsFor("", canon, ""); err == nil && len(rows) > 0 {
		for _, row := range rows {
			if localMachine().canonicalize(row.Path).path == canon {
				key.mainRepo, key.branch = row.MainRepo, row.Branch
				return key
			}
		}
	}
	if rows, err := d.store.UnsettledSavedCheckouts(); err == nil {
		for _, row := range rows {
			root := localMachine().canonicalize(row.Path).path
			if len(root) > bestLen && pathAtOrBelow(canon, root) {
				bestLen = len(root)
				key.mainRepo, key.branch = row.MainRepo, row.Branch
			}
		}
	}
	return key
}

func (d *Daemon) sharedCheckoutKey(ctx context.Context, dir string) checkoutKey {
	canon := localMachine().canonicalize(strings.TrimSpace(dir)).path
	if canon == "" {
		return checkoutKey{}
	}
	key := checkoutKey{path: canon}
	if mainRepo, branch, ok := quickGitCheckoutBranch(ctx, canon); ok {
		key.mainRepo, key.branch = mainRepo, branch
		return key
	}
	fallback := d.checkoutKeyForPath(canon)
	if key.mainRepo == "" {
		key.mainRepo = fallback.mainRepo
	}
	if key.branch == "" {
		key.branch = fallback.branch
	}
	return key
}

func quickGitCheckoutBranch(ctx context.Context, dir string) (mainRepo, branch string, ok bool) {
	if ctx != nil && context.Cause(ctx) != nil {
		return "", "", false
	}
	info, err := os.Stat(dir)
	if err != nil || !info.IsDir() {
		return "", "", false
	}
	root := localMachine().canonicalize(dir).path
	for {
		if ctx != nil && context.Cause(ctx) != nil {
			return "", "", false
		}
		gitPath := filepath.Join(root, ".git")
		entry, err := os.Lstat(gitPath)
		if err == nil {
			gitDir := ""
			commonDir := ""
			switch {
			case entry.IsDir():
				if headInfo, headErr := os.Lstat(filepath.Join(gitPath, "HEAD")); headErr == nil && headInfo.Mode().IsRegular() {
					gitDir = gitPath
					commonDir = gitPath
				}
			case entry.Mode().IsRegular():
				raw, readErr := os.ReadFile(gitPath)
				if readErr == nil {
					line := strings.TrimSpace(string(raw))
					if target, hasPrefix := strings.CutPrefix(line, "gitdir: "); hasPrefix {
						target = strings.TrimSpace(target)
						if target != "" {
							if !filepath.IsAbs(target) {
								target = filepath.Join(root, target)
							}
							gitDir = filepath.Clean(target)
							if commonRaw, commonErr := os.ReadFile(filepath.Join(gitDir, "commondir")); commonErr == nil {
								rel := strings.TrimSpace(string(commonRaw))
								if rel != "" {
									if !filepath.IsAbs(rel) {
										rel = filepath.Join(gitDir, rel)
									}
									commonDir = filepath.Clean(rel)
								}
							} else if filepath.Base(filepath.Dir(gitDir)) == "worktrees" {
								commonDir = filepath.Dir(filepath.Dir(gitDir))
							}
						}
					}
				}
			}
			if gitDir == "" || commonDir == "" || filepath.Base(commonDir) != ".git" {
				return "", "", false
			}
			headRaw, headErr := os.ReadFile(filepath.Join(gitDir, "HEAD"))
			if headErr != nil {
				return "", "", false
			}
			head := strings.TrimSpace(string(headRaw))
			ref, hasRef := strings.CutPrefix(head, "ref: refs/heads/")
			ref = strings.TrimSpace(ref)
			if !hasRef || ref == "" || ref == ".invalid" {
				return "", "", false
			}
			return localMachine().canonicalize(filepath.Dir(commonDir)).path, ref, true
		}
		if !os.IsNotExist(err) {
			return "", "", false
		}
		parent := filepath.Dir(root)
		if parent == root {
			return "", "", false
		}
		root = parent
	}
}
