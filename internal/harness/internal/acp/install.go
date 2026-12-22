package acp

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/download"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/protocol"
)

// downloadsEnv names a JSON file of downloads by harness that replaces the ones attn ships, as a test's fake server
// serves them.
const downloadsEnv = "ATTN_ACP_DOWNLOADS"

type installs struct {
	mu      sync.Mutex
	running *install
}

type install struct {
	stop  context.CancelFunc
	done  chan struct{}
	ended protocol.ChatInstall
}

func (h *Harness) Install(ctx context.Context, cancel bool) (protocol.ChatInstallResult, error) {
	if err := h.Off(); err != nil {
		return protocol.ChatInstallResult{}, err
	}
	run, err := h.installRun(cancel)
	if err != nil {
		return protocol.ChatInstallResult{}, err
	}
	select {
	case <-run.done:
	case <-ctx.Done():
		return protocol.ChatInstallResult{}, ctx.Err()
	}
	provider, err := h.Provider(ctx, true)
	if err != nil {
		return protocol.ChatInstallResult{}, err
	}
	return protocol.ChatInstallResult{Install: run.ended, Provider: provider}, nil
}

func (h *Harness) installRun(cancel bool) (*install, error) {
	h.installs.mu.Lock()
	defer h.installs.mu.Unlock()
	run := h.installs.running
	switch {
	case cancel && run == nil:
		return nil, fmt.Errorf("no install of %s is running", h.def.Harness.DisplayName)
	case cancel:
		run.stop()
		return run, nil
	case run != nil:
		return run, nil
	}
	ctx, stop := context.WithCancel(h.host.Life().Context())
	run = &install{stop: stop, done: make(chan struct{})}
	if !h.host.Life().Go("acpInstall", func() { h.runInstall(ctx, run) }) {
		stop()
		return nil, errors.New("attn is stopping")
	}
	h.installs.running = run
	return run, nil
}

func (h *Harness) runInstall(ctx context.Context, run *install) {
	defer run.stop()
	ended := protocol.ChatInstall{Provider: h.ProviderID(), Phase: protocol.ChatInstallPhaseSucceeded}
	if err := h.download(ctx); errors.Is(err, context.Canceled) {
		ended.Phase = protocol.ChatInstallPhaseCancelled
	} else if err != nil {
		ended.Phase, ended.Message = protocol.ChatInstallPhaseFailed, optional(err.Error())
		h.host.Logf("%s: download: %v", h.def.ID(), err)
	}
	h.installs.mu.Lock()
	run.ended = ended
	h.installs.running = nil
	h.installs.mu.Unlock()
	close(run.done)
}

func (h *Harness) downloadable() (version string, ok bool) {
	d, err := h.downloadOf()
	if err != nil {
		return "", false
	}
	if len(d.NPM) > 0 {
		_, ok = lookPath("npm", h.host.LoginEnv())
	} else {
		_, ok = d.Archives[platform()]
	}
	return d.Version, ok
}

func (h *Harness) downloadOf() (*chatdef.Download, error) {
	download := h.def.Download
	if path := os.Getenv(downloadsEnv); path != "" {
		downloads, err := readDownloads(path)
		if err != nil {
			return nil, err
		}
		download = downloads[string(h.def.ID())]
	}
	if download == nil {
		return nil, fmt.Errorf("attn has no download of %s", h.def.Harness.DisplayName)
	}
	return download, nil
}

func readDownloads(path string) (map[string]*chatdef.Download, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var downloads map[string]*chatdef.Download
	return downloads, json.Unmarshal(data, &downloads)
}

func platform() string { return runtime.GOOS + "-" + runtime.GOARCH }

func (h *Harness) downloaded() bool {
	_, err := os.Stat(harness.OwnProgram(h.host.DataDir(), h.def.ID(), harness.Chat, h.def.Executable))
	return err == nil
}

func (h *Harness) update() string {
	if _, ok := h.downloadable(); h.def.UpdatesItself || !ok {
		return ""
	}
	if running, err := h.host.Executable(h.def.ID(), harness.Chat, h.def.Executable, ""); err != nil || running != harness.OwnProgram(h.host.DataDir(), h.def.ID(), harness.Chat, h.def.Executable) {
		return ""
	}
	d, err := h.downloadOf()
	if err != nil {
		return ""
	}
	if download.Version(harness.OwnPrograms(h.host.DataDir(), h.def.ID(), harness.Chat)) == d.Version {
		return ""
	}
	return d.Version
}

func (h *Harness) Remove(context.Context) error {
	if err := h.Off(); err != nil {
		return err
	}
	h.installs.mu.Lock()
	defer h.installs.mu.Unlock()
	if h.installs.running != nil {
		return fmt.Errorf("a download of %s is running", h.def.Harness.DisplayName)
	}
	if !h.downloaded() {
		return fmt.Errorf("attn downloaded no %s on this machine", h.def.Harness.DisplayName)
	}
	return os.RemoveAll(harness.OwnPrograms(h.host.DataDir(), h.def.ID(), harness.Chat))
}

func (h *Harness) download(ctx context.Context) error {
	d, err := h.downloadOf()
	if err != nil {
		return err
	}
	if h.downloaded() && h.update() == "" {
		return nil
	}
	return download.Install(harness.OwnPrograms(h.host.DataDir(), h.def.ID(), harness.Chat), d.Version, func(scratch, into string) error {
		var err error
		if len(d.NPM) > 0 {
			err = h.npmInstall(ctx, d.NPM, into)
		} else {
			err = h.fetchArchive(ctx, d, scratch, into)
		}
		if err != nil {
			return err
		}
		if _, err := os.Stat(filepath.Join(into, h.def.Executable.Own)); err != nil {
			return fmt.Errorf("the download of %s holds no %s", h.def.Harness.DisplayName, h.def.Executable.Own)
		}
		return nil
	})
}

func (h *Harness) fetchArchive(ctx context.Context, d *chatdef.Download, scratch, into string) error {
	archive, ok := d.Archives[platform()]
	if !ok {
		return fmt.Errorf("attn has no download of %s for %s", h.def.Harness.DisplayName, platform())
	}
	return download.Unpacked(ctx, archive, scratch, into)
}

func (h *Harness) npmInstall(ctx context.Context, packages []string, into string) error {
	env := h.host.LoginEnv()
	npm, ok := lookPath("npm", env)
	if !ok {
		return fmt.Errorf("downloading %s needs npm on this machine", h.def.Harness.DisplayName)
	}
	if err := os.MkdirAll(into, 0o755); err != nil {
		return err
	}
	args := append([]string{"install", "--prefix", into, "--ignore-scripts", "--no-save", "--no-package-lock", "--no-audit", "--no-fund", "--omit=dev"}, packages...)
	cmd := exec.CommandContext(ctx, npm, args...)
	cmd.Env, cmd.Dir = env, into
	out, err := cmd.CombinedOutput()
	if ctx.Err() != nil {
		return ctx.Err()
	}
	if err != nil {
		return fmt.Errorf("npm install %s: %w: %s", strings.Join(packages, " "), err, strings.TrimSpace(string(out)))
	}
	return nil
}

func lookPath(name string, env []string) (string, bool) {
	for _, dir := range filepath.SplitList(envValue(env, "PATH")) {
		path := filepath.Join(dir, name)
		if info, err := os.Stat(path); err == nil && info.Mode().IsRegular() && info.Mode().Perm()&0o111 != 0 {
			return path, true
		}
	}
	return "", false
}

func envValue(env []string, key string) string {
	for i := len(env) - 1; i >= 0; i-- {
		if k, v, ok := strings.Cut(env[i], "="); ok && k == key {
			return v
		}
	}
	return ""
}

func (h *Harness) agentEnv(executable string, inAttn launchenv.Agent, attn *harness.AgentTools) []string {
	if h.def.AttnServerInEnv && attn != nil {
		inAttn.Own = []string{harness.AgentCredentialEnv + "=" + attn.Credential}
	}
	env := inAttn.Env(launchenv.MergeEnvironment(h.host.LoginEnv(), h.def.ExtraEnv(h.host.Setting, attn)))
	if path, ok := h.ownPATH(executable, env); ok {
		return launchenv.MergeEnvironment(env, []string{"PATH=" + path})
	}
	return env
}

func (h *Harness) inAttn(s harness.SessionID) launchenv.Agent {
	return launchenv.Agent{Name: string(h.def.ID()), Caller: string(harness.ChatAnchor(s)), Attn: launchenv.ActiveAttnExecutable(), Routing: h.host.SpawnRoutingEnv()}
}

func (h *Harness) ownPATH(executable string, env []string) (string, bool) {
	own := harness.OwnProgram(h.host.DataDir(), h.def.ID(), harness.Chat, h.def.Executable)
	if h.def.Executable.Own == "" || executable != own {
		return "", false
	}
	return filepath.Dir(own) + string(os.PathListSeparator) + envValue(env, "PATH"), true
}
