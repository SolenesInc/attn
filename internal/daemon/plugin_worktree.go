package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/store"
)

const (
	worktreeBeforeCreateSurface   = "worktree.before_create"
	worktreeCreateProviderSurface = "worktree.create"
	worktreeAfterCreateSurface    = "worktree.after_create"
	worktreeDeleteProviderSurface = "worktree.delete"
	worktreeCaptureSurface        = "worktree.capture"
	worktreeRestoreSurface        = "worktree.restore"

	defaultWorktreePluginCallTimeout         = 30 * time.Second
	defaultWorktreeCreateProviderCallTimeout = 2 * time.Minute
	maxWorktreePluginCallTimeout             = 30 * time.Minute

	providerStatusHandled = "handled"
	providerStatusDecline = "decline"
	providerStatusError   = "error"
)

type worktreeCreateProviderParams struct {
	MainRepo      string  `json:"main_repo"`
	Branch        string  `json:"branch"`
	StartingFrom  string  `json:"starting_from,omitempty"`
	RequestedPath *string `json:"requested_path"`
}

type worktreeCreateProviderResult struct {
	Status string `json:"status"`
	Path   string `json:"path,omitempty"`
	Branch string `json:"branch,omitempty"`
	Error  string `json:"error,omitempty"`
}

type worktreeDeleteProviderParams struct {
	MainRepo string `json:"main_repo"`
	Path     string `json:"path"`
	Branch   string `json:"branch,omitempty"`
	Force    bool   `json:"force"`
}

type worktreeDeleteProviderResult struct {
	Status string `json:"status"`
	Error  string `json:"error,omitempty"`
}

type worktreeAfterCreateHookParams struct {
	MainRepo string `json:"main_repo"`
	Path     string `json:"path"`
	Branch   string `json:"branch"`
}

func beforeCreateParams(mainRepo, branch, startingFrom, requestedPath string) worktreeCreateProviderParams {
	params := worktreeCreateProviderParams{
		MainRepo:     mainRepo,
		Branch:       branch,
		StartingFrom: startingFrom,
	}
	if requestedPath != "" {
		params.RequestedPath = &requestedPath
	}
	return params
}

func (d *Daemon) dispatchWorktreeBeforeCreateHooks(ctx context.Context, mainRepo, branch, startingFrom, requestedPath string) error {
	return d.dispatchWorktreeHooks(ctx, worktreeBeforeCreateSurface, beforeCreateParams(mainRepo, branch, startingFrom, requestedPath))
}

func (d *Daemon) dispatchWorktreeAfterCreateHooks(ctx context.Context, mainRepo, path, branch string) error {
	return d.dispatchWorktreeHooks(ctx, worktreeAfterCreateSurface, worktreeAfterCreateHookParams{
		MainRepo: mainRepo,
		Path:     path,
		Branch:   branch,
	})
}

func (d *Daemon) dispatchWorktreeHooks(ctx context.Context, surface string, params any) error {
	for _, handler := range d.ensurePluginRegistry().handlersForSurface(surface) {
		if err := d.callWorktreeHook(ctx, handler, surface, params); err != nil {
			return err
		}
	}
	return nil
}

func (d *Daemon) callWorktreeHook(ctx context.Context, handler pluginSurfaceHandler, surface string, params any) error {
	callCtx, cancel := context.WithTimeout(ctx, handler.Timeout)
	err := d.callPlugin(callCtx, handler.PluginName, surface, params, nil)
	cancel()
	if err != nil {
		d.logf("worktree hook plugin=%s surface=%s status=call_failed error=%s", handler.PluginName, surface, providerLogValue(err.Error()))
		return fmt.Errorf("worktree hook %q %s call failed: %w", handler.PluginName, surface, err)
	}
	d.logf("worktree hook plugin=%s surface=%s status=completed", handler.PluginName, surface)
	return nil
}

// runWorktreeHook runs one plugin's handler of a worktree hook surface. A launch fixes its hooks
// when it starts, so a step that runs after a daemon restart waits for its plugin to connect again.
func (d *Daemon) runWorktreeHook(ctx context.Context, plugin, surface string, params any) error {
	handler, err := d.awaitSurfaceHandler(ctx, plugin, surface)
	if err != nil {
		return err
	}
	return d.callWorktreeHook(ctx, handler, surface, params)
}

// awaitSurfaceHandler answers plugin's handler of surface, waiting for the plugin to connect while
// the daemon is still starting its plugins.
func (d *Daemon) awaitSurfaceHandler(ctx context.Context, plugin, surface string) (pluginSurfaceHandler, error) {
	for {
		handler, ok, registered := d.ensurePluginRegistry().surfaceHandler(plugin, surface)
		if ok {
			return handler, nil
		}
		select {
		case <-registered:
		case <-d.pluginStartEnded:
			if handler, ok, _ = d.ensurePluginRegistry().surfaceHandler(plugin, surface); ok {
				return handler, nil
			}
			return pluginSurfaceHandler{}, fmt.Errorf("plugin %q is not connected, so its %s did not run", plugin, surface)
		case <-ctx.Done():
			return pluginSurfaceHandler{}, ctx.Err()
		}
	}
}

// dispatchWorktreeCreateProvider answers the worktree the first provider that handles the request
// made, and that provider's name; no name means none handled it.
func (d *Daemon) dispatchWorktreeCreateProvider(ctx context.Context, mainRepo, branch, startingFrom, requestedPath string, acceptsEarlierWorktree bool) (string, string, string, error) {
	providers := d.ensurePluginRegistry().handlersForSurface(worktreeCreateProviderSurface)
	if len(providers) == 0 {
		return "", "", "", nil
	}
	preExisting := map[string]bool{}
	if !acceptsEarlierWorktree {
		var err error
		if preExisting, err = d.currentWorktreePathSet(ctx, mainRepo); err != nil {
			return "", "", "", fmt.Errorf("list worktrees before provider create: %w", err)
		}
	}

	params := beforeCreateParams(mainRepo, branch, startingFrom, requestedPath)
	for _, provider := range providers {
		var result worktreeCreateProviderResult
		callCtx, cancel := context.WithTimeout(ctx, provider.Timeout)
		err := d.callPlugin(callCtx, provider.PluginName, worktreeCreateProviderSurface, params, &result)
		cancel()
		if err != nil {
			d.logf("worktree provider plugin=%s surface=%s status=call_failed main_repo=%s branch=%s starting_from=%s requested_path=%s error=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath, providerLogValue(err.Error()))
			return "", "", "", fmt.Errorf("worktree provider %q create call failed: %w", provider.PluginName, err)
		}

		switch strings.TrimSpace(result.Status) {
		case providerStatusDecline:
			d.logf("worktree provider plugin=%s surface=%s status=decline main_repo=%s branch=%s starting_from=%s requested_path=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath)
			continue
		case providerStatusError:
			d.logf("worktree provider plugin=%s surface=%s status=error main_repo=%s branch=%s starting_from=%s requested_path=%s error=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath, providerLogValue(result.Error))
			return "", "", "", providerOperationError(provider.PluginName, worktreeCreateProviderSurface, result.Error)
		case providerStatusHandled:
			path, createdBranch, err := d.validateCreatedProviderWorktree(ctx, mainRepo, result, preExisting)
			if err != nil {
				d.logf("worktree provider plugin=%s surface=%s status=invalid_result main_repo=%s branch=%s starting_from=%s requested_path=%s error=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath, providerLogValue(err.Error()))
				return "", "", "", fmt.Errorf("worktree provider %q returned invalid create result: %w", provider.PluginName, err)
			}
			d.logf("worktree provider plugin=%s surface=%s status=handled main_repo=%s branch=%s created_branch=%s starting_from=%s requested_path=%s path=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, createdBranch, startingFrom, requestedPath, path)
			return path, createdBranch, provider.PluginName, nil
		default:
			d.logf("worktree provider plugin=%s surface=%s status=unsupported main_repo=%s branch=%s starting_from=%s requested_path=%s provider_status=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath, providerLogValue(result.Status))
			return "", "", "", fmt.Errorf("worktree provider %q returned unsupported create status %q", provider.PluginName, result.Status)
		}
	}

	d.logf("worktree provider surface=%s status=fallback main_repo=%s branch=%s starting_from=%s requested_path=%s", worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath)
	return "", "", "", nil
}

func (d *Daemon) dispatchWorktreeDeleteProvider(mainRepo, path, branch string, force bool) (bool, error) {
	providers := d.ensurePluginRegistry().handlersForSurface(worktreeDeleteProviderSurface)
	if len(providers) == 0 {
		return false, nil
	}

	params := worktreeDeleteProviderParams{
		MainRepo: mainRepo,
		Path:     path,
		Branch:   branch,
		Force:    force,
	}
	for _, provider := range providers {
		var result worktreeDeleteProviderResult
		ctx, cancel := context.WithTimeout(context.Background(), provider.Timeout)
		err := d.callPlugin(ctx, provider.PluginName, worktreeDeleteProviderSurface, params, &result)
		cancel()
		if err != nil {
			d.logf("worktree provider plugin=%s surface=%s status=call_failed main_repo=%s path=%s branch=%s error=%s", provider.PluginName, worktreeDeleteProviderSurface, mainRepo, path, branch, providerLogValue(err.Error()))
			return false, fmt.Errorf("worktree provider %q delete call failed: %w", provider.PluginName, err)
		}

		switch strings.TrimSpace(result.Status) {
		case providerStatusDecline:
			d.logf("worktree provider plugin=%s surface=%s status=decline main_repo=%s path=%s branch=%s", provider.PluginName, worktreeDeleteProviderSurface, mainRepo, path, branch)
			continue
		case providerStatusError:
			d.logf("worktree provider plugin=%s surface=%s status=error main_repo=%s path=%s branch=%s error=%s", provider.PluginName, worktreeDeleteProviderSurface, mainRepo, path, branch, providerLogValue(result.Error))
			return false, providerOperationError(provider.PluginName, worktreeDeleteProviderSurface, result.Error)
		case providerStatusHandled:
			if err := d.validateDeletedProviderWorktree(mainRepo, path); err != nil {
				d.logf("worktree provider plugin=%s surface=%s status=invalid_result main_repo=%s path=%s branch=%s error=%s", provider.PluginName, worktreeDeleteProviderSurface, mainRepo, path, branch, providerLogValue(err.Error()))
				return false, fmt.Errorf("worktree provider %q returned invalid delete result: %w", provider.PluginName, err)
			}
			d.logf("worktree provider plugin=%s surface=%s status=handled main_repo=%s path=%s branch=%s", provider.PluginName, worktreeDeleteProviderSurface, mainRepo, path, branch)
			return true, nil
		default:
			d.logf("worktree provider plugin=%s surface=%s status=unsupported main_repo=%s path=%s branch=%s provider_status=%s", provider.PluginName, worktreeDeleteProviderSurface, mainRepo, path, branch, providerLogValue(result.Status))
			return false, fmt.Errorf("worktree provider %q returned unsupported delete status %q", provider.PluginName, result.Status)
		}
	}

	d.logf("worktree provider surface=%s status=fallback main_repo=%s path=%s branch=%s", worktreeDeleteProviderSurface, mainRepo, path, branch)
	return false, nil
}

func defaultWorktreeSurfaceTimeout(surface string) time.Duration {
	if surface == worktreeCreateProviderSurface || surface == worktreeRestoreSurface {
		return defaultWorktreeCreateProviderCallTimeout
	}
	return defaultWorktreePluginCallTimeout
}

func providerOperationError(pluginName, surface, message string) error {
	message = strings.TrimSpace(message)
	if message == "" {
		message = "provider reported an error"
	}
	return fmt.Errorf("worktree provider %q %s: %s", pluginName, surface, message)
}

func providerLogValue(value string) string {
	value = strings.TrimSpace(value)
	if len(value) <= 500 {
		return value
	}
	return value[:500] + "...(truncated)"
}

func (d *Daemon) validateCreatedProviderWorktree(ctx context.Context, mainRepo string, result worktreeCreateProviderResult, preExisting map[string]bool) (string, string, error) {
	path := localMachine().canonicalize(strings.TrimSpace(result.Path)).path
	if path == "" {
		return "", "", fmt.Errorf("handled create result is missing path")
	}
	if preExisting[path] {
		return "", "", fmt.Errorf("handled create result path %q already existed before provider create", path)
	}

	branch := strings.TrimSpace(result.Branch)
	if branch == "" {
		return "", "", fmt.Errorf("handled create result is missing branch")
	}

	worktrees, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) ([]git.WorktreeEntry, error) {
		return client.ObserveLiveWorktrees(ctx, mainRepo)
	})
	if err != nil {
		return "", "", fmt.Errorf("list worktrees: %w", err)
	}
	for _, worktree := range worktrees {
		if localMachine().canonicalize(worktree.Path).path != path {
			continue
		}
		if worktree.Branch != branch {
			return "", "", fmt.Errorf("created worktree branch is %q, provider reported %q", worktree.Branch, branch)
		}
		return path, branch, nil
	}

	return "", "", fmt.Errorf("created path %q is not a worktree of %q", path, mainRepo)
}

func (d *Daemon) currentWorktreePathSet(ctx context.Context, mainRepo string) (map[string]bool, error) {
	worktrees, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) ([]git.WorktreeEntry, error) {
		return client.ObserveLiveWorktrees(ctx, mainRepo)
	})
	if err != nil {
		return nil, err
	}
	paths := make(map[string]bool, len(worktrees))
	for _, worktree := range worktrees {
		paths[localMachine().canonicalize(worktree.Path).path] = true
	}
	return paths, nil
}

func (d *Daemon) validateDeletedProviderWorktree(mainRepo, path string) error {
	expectedPath := localMachine().canonicalize(path).path
	worktrees, err := gitValue(context.Background(), d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) ([]git.WorktreeEntry, error) {
		return client.ObserveLiveWorktrees(ctx, mainRepo)
	})
	if err != nil {
		return fmt.Errorf("list worktrees: %w", err)
	}
	for _, worktree := range worktrees {
		if localMachine().canonicalize(worktree.Path).path == expectedPath {
			return fmt.Errorf("deleted path %q is still a worktree of %q", expectedPath, mainRepo)
		}
	}
	return nil
}

type worktreeSetupParams struct {
	MainRepo string          `json:"main_repo"`
	Path     string          `json:"path"`
	Branch   string          `json:"branch"`
	Tip      string          `json:"tip"`
	Setup    json.RawMessage `json:"setup,omitempty"`
}

type worktreeCaptureResult struct {
	Status      string                `json:"status"`
	Setup       json.RawMessage       `json:"setup,omitempty"`
	Rebuildable []worktreeRebuildable `json:"rebuildable,omitempty"`
	Error       string                `json:"error,omitempty"`
}

type worktreeRebuildable struct {
	Path string `json:"path"`
	From string `json:"from,omitempty"`
}

type worktreeRestoreResult struct {
	Status string `json:"status"`
	Error  string `json:"error,omitempty"`
}

// setupOfNewWorktree names the plugins that set up a worktree attn makes now: the provider that made
// it, if any, and every worktree.after_create hook, which runs on it next.
func (d *Daemon) setupOfNewWorktree(provider string) store.WorktreeSetup {
	setup := store.WorktreeSetup{Known: true}
	if provider != "" {
		setup.Plugins = append(setup.Plugins, provider)
	}
	for _, hook := range d.ensurePluginRegistry().handlersForSurface(worktreeAfterCreateSurface) {
		if !slices.Contains(setup.Plugins, hook.PluginName) {
			setup.Plugins = append(setup.Plugins, hook.PluginName)
		}
	}
	return setup
}

// setupPluginsOf names the plugins whose setup a removal of wt must capture. For a worktree attn did
// not record, that is every plugin installed that makes, sets up or deletes worktrees.
func (d *Daemon) setupPluginsOf(wt *store.Worktree) store.WorktreeSetup {
	if wt.Setup.Known {
		return wt.Setup
	}
	setup := store.WorktreeSetup{}
	registry := d.ensurePluginRegistry()
	for _, surface := range []string{worktreeCreateProviderSurface, worktreeAfterCreateSurface, worktreeDeleteProviderSurface} {
		for _, handler := range registry.handlersForSurface(surface) {
			if !slices.Contains(setup.Plugins, handler.PluginName) {
				setup.Plugins = append(setup.Plugins, handler.PluginName)
			}
		}
	}
	return setup
}

// captureWorktreeSetup asks each plugin that set wt up what it needs to set it up again. Capture
// only reads. A plugin attn recorded as setting wt up must answer; one it did not record may decline.
func (d *Daemon) captureWorktreeSetup(ctx context.Context, wt *store.Worktree, plugins store.WorktreeSetup, tip string) ([]store.PluginSetup, *removalFailure) {
	registry := d.ensurePluginRegistry()
	params := worktreeSetupParams{MainRepo: wt.MainRepo, Path: wt.Path, Branch: wt.Branch, Tip: tip}
	var captured []store.PluginSetup
	for _, plugin := range plugins.Plugins {
		if registry.get(plugin) == nil {
			return nil, keptCheckout(wt.Path, "plugin %s set it up and is not connected, so its setup could not be saved; try again once it is", plugin)
		}
		handler, ok, _ := registry.surfaceHandler(plugin, worktreeCaptureSurface)
		if !ok {
			return nil, keptCheckout(wt.Path, "plugin %s set it up and cannot set it up again, because it does not handle %s", plugin, worktreeCaptureSurface)
		}
		var result worktreeCaptureResult
		callCtx, cancel := context.WithTimeout(ctx, handler.Timeout)
		err := d.callPlugin(callCtx, plugin, worktreeCaptureSurface, params, &result)
		cancel()
		if err != nil {
			d.logf("worktree setup plugin=%s surface=%s status=call_failed path=%s error=%s", plugin, worktreeCaptureSurface, wt.Path, providerLogValue(err.Error()))
			return nil, keptCheckout(wt.Path, "asking plugin %s for its setup failed: %v", plugin, err)
		}
		d.logf("worktree setup plugin=%s surface=%s status=%s path=%s", plugin, worktreeCaptureSurface, providerLogValue(result.Status), wt.Path)
		switch strings.TrimSpace(result.Status) {
		case providerStatusHandled:
			rebuildable, err := pinRebuildable(wt.Path, result.Rebuildable)
			if err != nil {
				return nil, keptCheckout(wt.Path, "plugin %s: %v", plugin, err)
			}
			captured = append(captured, store.PluginSetup{Plugin: plugin, Setup: result.Setup, Rebuildable: rebuildable})
		case providerStatusDecline:
			if plugins.Known {
				return nil, keptCheckout(wt.Path, "plugin %s set it up and declined to save its setup", plugin)
			}
		case providerStatusError:
			return nil, keptCheckout(wt.Path, "%v", providerOperationError(plugin, worktreeCaptureSurface, result.Error))
		default:
			return nil, keptCheckout(wt.Path, "plugin %s answered %s with unsupported status %q", plugin, worktreeCaptureSurface, result.Status)
		}
	}
	return captured, nil
}

// restoreWorktreeSetup replays each plugin's setup on a checkout put back from its saved generation,
// in the order it was captured, waiting for a plugin that has not connected yet since attn started.
func (d *Daemon) restoreWorktreeSetup(ctx context.Context, row store.SavedCheckout) error {
	for _, setup := range row.Setup {
		handler, err := d.awaitSurfaceHandler(ctx, setup.Plugin, worktreeRestoreSurface)
		if err != nil {
			return err
		}
		params := worktreeSetupParams{MainRepo: row.MainRepo, Path: row.Path, Branch: row.Branch, Tip: row.Head, Setup: setup.Setup}
		var result worktreeRestoreResult
		callCtx, cancel := context.WithTimeout(ctx, handler.Timeout)
		err = d.callPlugin(callCtx, setup.Plugin, worktreeRestoreSurface, params, &result)
		cancel()
		if err != nil {
			d.logf("worktree setup plugin=%s surface=%s status=call_failed path=%s error=%s", setup.Plugin, worktreeRestoreSurface, row.Path, providerLogValue(err.Error()))
			return fmt.Errorf("plugin %s could not set %s up again: %w", setup.Plugin, row.Path, err)
		}
		d.logf("worktree setup plugin=%s surface=%s status=%s path=%s", setup.Plugin, worktreeRestoreSurface, providerLogValue(result.Status), row.Path)
		switch strings.TrimSpace(result.Status) {
		case providerStatusHandled:
		case providerStatusError:
			return providerOperationError(setup.Plugin, worktreeRestoreSurface, result.Error)
		default:
			return fmt.Errorf("plugin %s answered %s for %s with %q, so its setup is not back", setup.Plugin, worktreeRestoreSurface, row.Path, result.Status)
		}
		for _, entry := range setup.Rebuildable {
			made := filepath.Join(row.Path, filepath.FromSlash(entry.Path))
			if entry.From != "" {
				changed, err := copiedFileBack(made, entry)
				if err != nil {
					return fmt.Errorf("plugin %s set %s up again, but %s: %w", setup.Plugin, row.Path, entry.Path, err)
				}
				if changed != "" {
					d.logf("worktree setup plugin=%s path=%s: %s", setup.Plugin, row.Path, changed)
				}
			} else if info, err := os.Lstat(made); err != nil || !info.IsDir() {
				return fmt.Errorf("plugin %s set %s up again, but did not make %s again", setup.Plugin, row.Path, entry.Path)
			}
		}
	}
	return nil
}

// vouchedEntries are the ignored entries plugins said their restore makes again.
func vouchedEntries(setups []store.PluginSetup) []git.Vouched {
	var vouched []git.Vouched
	for _, setup := range setups {
		for _, entry := range setup.Rebuildable {
			vouched = append(vouched, git.Vouched{Path: entry.Path, From: entry.From})
		}
	}
	return vouched
}

// pinRebuildable accepts what a plugin said its restore makes again only for entries inside the
// checkout reached without a link: a directory, or a file whose source outside the checkout holds
// the same bytes now, which it pins by their sum.
func pinRebuildable(root string, entries []worktreeRebuildable) ([]store.Rebuildable, error) {
	pinned := make([]store.Rebuildable, 0, len(entries))
	for _, entry := range entries {
		rel := filepath.Clean(filepath.FromSlash(entry.Path))
		if entry.Path == "" || filepath.IsAbs(rel) || rel == "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) ||
			strings.SplitN(filepath.ToSlash(rel), "/", 2)[0] == ".git" {
			return nil, fmt.Errorf("rebuildable %q is not a path inside the checkout", entry.Path)
		}
		parts := strings.Split(rel, string(filepath.Separator))
		at := root
		var info fs.FileInfo
		for i, part := range parts {
			at = filepath.Join(at, part)
			var err error
			if info, err = os.Lstat(at); err != nil {
				if errors.Is(err, fs.ErrNotExist) {
					break
				}
				return nil, err
			}
			if i < len(parts)-1 && info.Mode()&fs.ModeSymlink != 0 {
				return nil, fmt.Errorf("rebuildable %q is reached through the link %s", entry.Path, filepath.Join(parts[:i+1]...))
			}
		}
		kept := store.Rebuildable{Path: entry.Path, From: entry.From}
		switch {
		case entry.From != "":
			made := filepath.Join(root, rel)
			if err := git.SameBytes(made, entry.From, root); err != nil {
				return nil, fmt.Errorf("rebuildable %q: %w", entry.Path, err)
			}
			sum, err := git.FileSum(made)
			if err != nil {
				return nil, fmt.Errorf("rebuildable %q: %w", entry.Path, err)
			}
			kept.Sha256 = sum
		case info != nil && !info.IsDir():
			return nil, fmt.Errorf("rebuildable %q is not a directory and names no source to copy it from", entry.Path)
		}
		pinned = append(pinned, kept)
	}
	return pinned, nil
}

// copiedFileBack checks that restore copied entry back from its source, which may hold other bytes
// than when the worktree was saved, and says when it does. A source that is gone keeps the worktree
// saved.
func copiedFileBack(made string, entry store.Rebuildable) (changed string, err error) {
	source, err := git.FileSum(entry.From)
	switch {
	case errors.Is(err, fs.ErrNotExist):
		return "", fmt.Errorf("its source %s is gone", entry.From)
	case err != nil:
		return "", fmt.Errorf("its source %s: %w", entry.From, err)
	}
	if got, err := git.FileSum(made); err != nil || got != source {
		return "", fmt.Errorf("it does not hold the bytes of %s", entry.From)
	}
	if source != entry.Sha256 {
		return sourceChanged(entry), nil
	}
	return "", nil
}

func sourceChanged(entry store.Rebuildable) string {
	return fmt.Sprintf("%s comes back with the current bytes of %s, which changed since the worktree was saved", entry.Path, entry.From)
}

// changedSources says which files a return of row copies from a source that changed since it was saved.
func changedSources(row store.SavedCheckout) []string {
	var changed []string
	for _, setup := range row.Setup {
		for _, entry := range setup.Rebuildable {
			if entry.From == "" {
				continue
			}
			if sum, err := git.FileSum(entry.From); err == nil && sum != entry.Sha256 {
				changed = append(changed, sourceChanged(entry))
			}
		}
	}
	return changed
}
