package daemon

import (
	"context"
	"fmt"
	"os"
	"slices"
	"strings"
	"sync"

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
		if out.path != "" && out.extraPath == "" {
			out.extraPath = out.path
		}
		out.path = other.path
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

func (c *checkoutCoordinator) acquireShared(ctx context.Context, dir string) (*checkoutLease, error) {
	key := normalizeCheckoutKey(checkoutKey{path: dir})
	if key.path == "" {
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

func (c *checkoutCoordinator) coveringSettling(dir string) (<-chan struct{}, string) {
	dir = localMachine().canonicalize(dir).path
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, held := range c.leases {
		if root, ok := held.key.coversPath(dir); ok && held.kind == checkoutLeaseSettling {
			return held.done, root
		}
	}
	return nil, ""
}

func (c *checkoutCoordinator) coveringRemoving(dir string) string {
	dir = localMachine().canonicalize(dir).path
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, held := range c.leases {
		if root, ok := held.key.coversPath(dir); ok && held.kind == checkoutLeaseRemoving {
			return root
		}
	}
	return ""
}

func (c *checkoutCoordinator) covering(dir string, ignore *checkoutLease) string {
	dir = localMachine().canonicalize(dir).path
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, held := range c.leases {
		if _, ok := held.key.coversPath(dir); ok && held != ignore {
			return held.kind.doing()
		}
	}
	return ""
}

func (c *checkoutCoordinator) awaitRestore(ctx context.Context, dir string) error {
	dir = localMachine().canonicalize(dir).path
	for {
		c.mu.Lock()
		var done <-chan struct{}
		var kind checkoutLeaseKind
		for _, held := range c.leases {
			if _, ok := held.key.coversPath(dir); ok && (held.kind == checkoutLeaseRestoring || (held.kind == checkoutLeaseSettling && held.settlingRestore) || held.kind == checkoutLeaseCreating) {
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
