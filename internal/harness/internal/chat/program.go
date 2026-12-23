package chat

import (
	"context"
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

type Program struct {
	def    chatdef.Definition
	host   harness.Host
	newest Newest

	mu      sync.Mutex
	running *install
}

type Newest func(ctx context.Context, lookAgain bool) (*chatdef.Download, error)

type install struct {
	stop  context.CancelFunc
	done  chan struct{}
	ended protocol.ChatInstall
}

func NewProgram(def chatdef.Definition, host harness.Host, newest Newest) *Program {
	return &Program{def: def, host: host, newest: newest}
}

func (p *Program) Install(ctx context.Context, cancel bool, provider func(context.Context, bool) (protocol.ChatProvider, error)) (protocol.ChatInstallResult, error) {
	ended, err := p.install(ctx, cancel)
	if err != nil {
		return protocol.ChatInstallResult{}, err
	}
	now, err := provider(ctx, true)
	if err != nil {
		return protocol.ChatInstallResult{}, err
	}
	return protocol.ChatInstallResult{Install: ended, Provider: now}, nil
}

func (p *Program) Update(ctx context.Context) (bool, error) {
	if !p.kept() {
		return false, nil
	}
	d, err := p.newest(ctx, true)
	if err != nil || d.Version == p.version() {
		return false, err
	}
	ended, err := p.install(ctx, false)
	if err != nil {
		return false, err
	}
	if ended.Phase == protocol.ChatInstallPhaseFailed {
		return false, errors.New(protocol.Deref(ended.Message))
	}
	return ended.Phase == protocol.ChatInstallPhaseSucceeded, nil
}

func (p *Program) Remove() error {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.running != nil {
		return fmt.Errorf("a download of %s is running", p.def.Harness.DisplayName)
	}
	if !p.Downloaded() {
		return fmt.Errorf("attn downloaded no %s on this machine", p.def.Harness.DisplayName)
	}
	return os.RemoveAll(p.dir())
}

func (p *Program) Downloadable(ctx context.Context) (version string, ok bool) {
	d, err := p.newest(ctx, false)
	if err != nil {
		return "", false
	}
	if len(d.NPM) > 0 {
		_, ok = lookPath("npm", p.host.LoginEnv())
	} else {
		_, ok = d.Archives[platform()]
	}
	return d.Version, ok
}

func (p *Program) Newer(ctx context.Context) string {
	if !p.kept() {
		return ""
	}
	if version, ok := p.Downloadable(ctx); ok && version != p.version() {
		return version
	}
	return ""
}

func (p *Program) Downloaded() bool {
	_, err := os.Stat(p.Path())
	return err == nil
}

func (p *Program) Path() string {
	return harness.OwnProgram(p.host.DataDir(), p.def.ID(), harness.Chat, p.def.Executable)
}

func (p *Program) dir() string {
	return harness.OwnPrograms(p.host.DataDir(), p.def.ID(), harness.Chat)
}

func (p *Program) version() string { return download.Version(p.dir()) }

func (p *Program) Kept() string {
	if !p.kept() {
		return ""
	}
	return p.version()
}

func (p *Program) kept() bool {
	runs, err := p.host.Executable(p.def.ID(), harness.Chat, p.def.Executable, "")
	return err == nil && runs == p.Path() && !p.def.UpdatesItself
}

func (p *Program) install(ctx context.Context, cancel bool) (protocol.ChatInstall, error) {
	run, err := p.installRun(cancel)
	if err != nil {
		return protocol.ChatInstall{}, err
	}
	select {
	case <-run.done:
		return run.ended, nil
	case <-ctx.Done():
		return protocol.ChatInstall{}, ctx.Err()
	}
}

func (p *Program) installRun(cancel bool) (*install, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	run := p.running
	switch {
	case cancel && run == nil:
		return nil, fmt.Errorf("no install of %s is running", p.def.Harness.DisplayName)
	case cancel:
		run.stop()
		return run, nil
	case run != nil:
		return run, nil
	}
	ctx, stop := context.WithCancel(p.host.Life().Context())
	run = &install{stop: stop, done: make(chan struct{})}
	if !p.host.Life().Go("chatProgramInstall", func() { p.runInstall(ctx, run) }) {
		stop()
		return nil, errors.New("attn is stopping")
	}
	p.running = run
	return run, nil
}

func (p *Program) runInstall(ctx context.Context, run *install) {
	defer run.stop()
	ended := protocol.ChatInstall{Provider: p.def.ProviderID(), Phase: protocol.ChatInstallPhaseSucceeded}
	if err := p.download(ctx); errors.Is(err, context.Canceled) {
		ended.Phase = protocol.ChatInstallPhaseCancelled
	} else if err != nil {
		ended.Phase, ended.Message = protocol.ChatInstallPhaseFailed, protocol.Ptr(err.Error())
		p.host.Logf("%s: download: %v", p.def.ID(), err)
	}
	p.mu.Lock()
	run.ended = ended
	p.running = nil
	p.mu.Unlock()
	close(run.done)
}

func (p *Program) download(ctx context.Context) error {
	d, err := p.newest(ctx, true)
	if err != nil {
		return err
	}
	if p.Downloaded() && (!p.kept() || d.Version == p.version()) {
		return nil
	}
	return download.Install(p.dir(), d.Version, func(scratch, into string) error {
		var err error
		if len(d.NPM) > 0 {
			err = p.npmInstall(ctx, d.NPM, into)
		} else {
			err = p.fetchArchive(ctx, d, scratch, into)
		}
		if err != nil {
			return err
		}
		if _, err := os.Stat(filepath.Join(into, p.def.Executable.Own)); err != nil {
			return fmt.Errorf("the download of %s holds no %s", p.def.Harness.DisplayName, p.def.Executable.Own)
		}
		return nil
	})
}

func (p *Program) fetchArchive(ctx context.Context, d *chatdef.Download, scratch, into string) error {
	archive, ok := d.Archives[platform()]
	if !ok {
		return fmt.Errorf("attn has no download of %s for %s", p.def.Harness.DisplayName, platform())
	}
	return download.Unpacked(ctx, archive, scratch, into)
}

func (p *Program) npmInstall(ctx context.Context, packages []string, into string) error {
	env := p.host.LoginEnv()
	npm, ok := lookPath("npm", env)
	if !ok {
		return fmt.Errorf("downloading %s needs npm on this machine", p.def.Harness.DisplayName)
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

func platform() string { return runtime.GOOS + "-" + runtime.GOARCH }

func lookPath(name string, env []string) (string, bool) {
	for _, dir := range filepath.SplitList(launchenv.Lookup(env, "PATH")) {
		path := filepath.Join(dir, name)
		if info, err := os.Stat(path); err == nil && info.Mode().IsRegular() && info.Mode().Perm()&0o111 != 0 {
			return path, true
		}
	}
	return "", false
}
