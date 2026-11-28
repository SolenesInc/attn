package daemon

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/git"
)

const (
	worktreeBeforeCreateSurface   = "worktree.before_create"
	worktreeCreateProviderSurface = "worktree.create"
	worktreeAfterCreateSurface    = "worktree.after_create"
	worktreeDeleteProviderSurface = "worktree.delete"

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

func (d *Daemon) dispatchWorktreeCreateProvider(ctx context.Context, mainRepo, branch, startingFrom, requestedPath string, acceptsEarlierWorktree bool) (string, string, bool, error) {
	providers := d.ensurePluginRegistry().handlersForSurface(worktreeCreateProviderSurface)
	if len(providers) == 0 {
		return "", "", false, nil
	}
	preExisting := map[string]bool{}
	if !acceptsEarlierWorktree {
		var err error
		if preExisting, err = d.currentWorktreePathSet(ctx, mainRepo); err != nil {
			return "", "", false, fmt.Errorf("list worktrees before provider create: %w", err)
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
			return "", "", false, fmt.Errorf("worktree provider %q create call failed: %w", provider.PluginName, err)
		}

		switch strings.TrimSpace(result.Status) {
		case providerStatusDecline:
			d.logf("worktree provider plugin=%s surface=%s status=decline main_repo=%s branch=%s starting_from=%s requested_path=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath)
			continue
		case providerStatusError:
			d.logf("worktree provider plugin=%s surface=%s status=error main_repo=%s branch=%s starting_from=%s requested_path=%s error=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath, providerLogValue(result.Error))
			return "", "", false, providerOperationError(provider.PluginName, worktreeCreateProviderSurface, result.Error)
		case providerStatusHandled:
			path, createdBranch, err := d.validateCreatedProviderWorktree(ctx, mainRepo, result, preExisting)
			if err != nil {
				d.logf("worktree provider plugin=%s surface=%s status=invalid_result main_repo=%s branch=%s starting_from=%s requested_path=%s error=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath, providerLogValue(err.Error()))
				return "", "", false, fmt.Errorf("worktree provider %q returned invalid create result: %w", provider.PluginName, err)
			}
			d.logf("worktree provider plugin=%s surface=%s status=handled main_repo=%s branch=%s created_branch=%s starting_from=%s requested_path=%s path=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, createdBranch, startingFrom, requestedPath, path)
			return path, createdBranch, true, nil
		default:
			d.logf("worktree provider plugin=%s surface=%s status=unsupported main_repo=%s branch=%s starting_from=%s requested_path=%s provider_status=%s", provider.PluginName, worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath, providerLogValue(result.Status))
			return "", "", false, fmt.Errorf("worktree provider %q returned unsupported create status %q", provider.PluginName, result.Status)
		}
	}

	d.logf("worktree provider surface=%s status=fallback main_repo=%s branch=%s starting_from=%s requested_path=%s", worktreeCreateProviderSurface, mainRepo, branch, startingFrom, requestedPath)
	return "", "", false, nil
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
	if surface == worktreeCreateProviderSurface {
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
