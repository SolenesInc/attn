package acp

import (
	"archive/tar"
	"archive/zip"
	"compress/gzip"
	"context"
	"crypto/sha256"
	"crypto/sha512"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"hash"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/acpdef"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/protocol"
)

// mostArchiveBytes is a tripwire on a download's size, so a server that streams without end fails here and not when
// the disk is full. Receipt (2026-12-09): the largest archive attn downloads, claude-agent-acp 0.115.1 for
// linux-x64, is 246,186,474 bytes.
const mostArchiveBytes = 1 << 30

// downloadsEnv names a JSON file of downloads by harness that replaces the ones attn ships, as a test's fake server
// serves them.
const downloadsEnv = "ATTN_ACP_DOWNLOADS"

// versionFile, in the folder of a program attn downloaded, holds the version attn downloaded.
const versionFile = ".attn-version"

// installs holds the one install of the agent that runs, which every chat_install for it joins.
type installs struct {
	mu      sync.Mutex
	running *install
}

type install struct {
	stop  context.CancelFunc
	done  chan struct{}
	ended protocol.ChatInstall
}

// Install downloads the agent into attn's own folder, or joins the download that runs, or with cancel stops it, and
// answers once it has ended, with the agent's account as it is after it.
func (h *Harness) Install(ctx context.Context, cancel bool) (protocol.ChatInstallResult, error) {
	if err := h.on(); err != nil {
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
	providers, err := h.Providers(ctx, true)
	if err != nil {
		return protocol.ChatInstallResult{}, err
	}
	return protocol.ChatInstallResult{Install: run.ended, Provider: providers[0]}, nil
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
	ended := protocol.ChatInstall{Provider: h.providerID(), Phase: protocol.ChatInstallPhaseSucceeded}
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

// downloadable is the version attn downloads of the agent on this machine, if it can.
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

func (h *Harness) downloadOf() (*acpdef.Download, error) {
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

func readDownloads(path string) (map[string]*acpdef.Download, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var downloads map[string]*acpdef.Download
	return downloads, json.Unmarshal(data, &downloads)
}

func platform() string { return runtime.GOOS + "-" + runtime.GOARCH }

// downloaded says attn downloaded the agent's program on this machine.
func (h *Harness) downloaded() bool {
	_, err := os.Stat(harness.OwnProgram(h.host.DataDir(), h.def.ID(), harness.Chat, h.def.Executable))
	return err == nil
}

// update is the version a download puts in place of the program attn downloaded before, when that program runs and
// attn downloaded it at another version; empty for an agent that updates itself.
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
	recorded, _ := os.ReadFile(filepath.Join(harness.OwnPrograms(h.host.DataDir(), h.def.ID(), harness.Chat), versionFile))
	if strings.TrimSpace(string(recorded)) == d.Version {
		return ""
	}
	return d.Version
}

// Remove deletes the program attn downloaded for the agent, never one installed otherwise, unless a download runs.
func (h *Harness) Remove(context.Context) error {
	if err := h.on(); err != nil {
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

// download puts the agent's program in attn's own folder, unless it is there at the version attn downloads or the
// agent updates itself: it builds in a folder of its own beside it and moves the program in last, so a download that
// fails or is stopped leaves the program that was there.
func (h *Harness) download(ctx context.Context) error {
	d, err := h.downloadOf()
	if err != nil {
		return err
	}
	if h.downloaded() && h.update() == "" {
		return nil
	}
	dir := harness.OwnPrograms(h.host.DataDir(), h.def.ID(), harness.Chat)
	programs := filepath.Dir(dir)
	if err := os.MkdirAll(programs, 0o755); err != nil {
		return err
	}
	prefix := ".install-" + string(h.def.ID()) + "-"
	if stale, err := filepath.Glob(filepath.Join(programs, prefix+"*")); err == nil {
		for _, s := range stale {
			_ = os.RemoveAll(s)
		}
	}
	staging, err := os.MkdirTemp(programs, prefix)
	if err != nil {
		return err
	}
	defer os.RemoveAll(staging)
	unpacked := filepath.Join(staging, "program")
	if len(d.NPM) > 0 {
		err = h.npmInstall(ctx, d.NPM, unpacked)
	} else {
		err = h.fetchArchive(ctx, d, staging, unpacked)
	}
	if err != nil {
		return err
	}
	if _, err := os.Stat(filepath.Join(unpacked, h.def.Executable.Own)); err != nil {
		return fmt.Errorf("the download of %s holds no %s", h.def.Harness.DisplayName, h.def.Executable.Own)
	}
	if err := os.WriteFile(filepath.Join(unpacked, versionFile), []byte(d.Version+"\n"), 0o644); err != nil {
		return err
	}
	if err := os.RemoveAll(dir); err != nil {
		return err
	}
	return os.Rename(unpacked, dir)
}

func (h *Harness) fetchArchive(ctx context.Context, d *acpdef.Download, staging, into string) error {
	archive, ok := d.Archives[platform()]
	if !ok {
		return fmt.Errorf("attn has no download of %s for %s", h.def.Harness.DisplayName, platform())
	}
	file := filepath.Join(staging, "archive")
	if err := fetch(ctx, archive, file); err != nil {
		return err
	}
	if err := unpack(file, archive.URL, into); err != nil {
		return fmt.Errorf("unpack %s: %w", archive.URL, err)
	}
	return nil
}

// npmInstall installs packages into the folder into with the machine's npm, which checks each against the registry's
// integrity hash, running none of their install scripts.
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

// lookPath finds the program name on the PATH of env.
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

// agentEnv is the environment the agent at executable runs in: the login environment and its definition's under
// inAttn, with the folder of a program attn downloaded first on PATH, ahead of attn's own, so it finds what came with
// it, as codex-acp finds codex.
func (h *Harness) agentEnv(executable string, inAttn launchenv.Agent) []string {
	env := inAttn.Env(append(append([]string(nil), h.host.LoginEnv()...), h.def.Env...))
	if path, ok := h.ownPATH(executable, env); ok {
		return launchenv.MergeEnvironment(env, []string{"PATH=" + path})
	}
	return env
}

// inAttn is attn's part of the environment of chat s's agent, as a terminal's agent gets it.
func (h *Harness) inAttn(s harness.SessionID) launchenv.Agent {
	return launchenv.Agent{Name: string(h.def.ID()), Caller: string(harness.ChatAnchor(s)), Attn: launchenv.ActiveAttnExecutable(), Routing: h.host.SpawnRoutingEnv()}
}

// ownPATH is the PATH in env with the folder of executable first, when executable is the program attn downloaded.
func (h *Harness) ownPATH(executable string, env []string) (string, bool) {
	own := harness.OwnProgram(h.host.DataDir(), h.def.ID(), harness.Chat, h.def.Executable)
	if h.def.Executable.Own == "" || executable != own {
		return "", false
	}
	return filepath.Dir(own) + string(os.PathListSeparator) + envValue(env, "PATH"), true
}

func fetch(ctx context.Context, archive acpdef.Archive, file string) error {
	algorithm, want, _ := strings.Cut(archive.Digest, ":")
	var sum hash.Hash
	switch algorithm {
	case "sha256":
		sum = sha256.New()
	case "sha512":
		sum = sha512.New()
	default:
		return fmt.Errorf("attn cannot check the digest %q of %s", archive.Digest, archive.URL)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, archive.URL, nil)
	if err != nil {
		return err
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return fmt.Errorf("download %s: %w", archive.URL, err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("%s answered %s", archive.URL, resp.Status)
	}
	out, err := os.Create(file)
	if err != nil {
		return err
	}
	n, err := io.Copy(io.MultiWriter(out, sum), io.LimitReader(resp.Body, mostArchiveBytes+1))
	if closeErr := out.Close(); err == nil {
		err = closeErr
	}
	switch {
	case err != nil:
		return fmt.Errorf("download %s: %w", archive.URL, err)
	case n > mostArchiveBytes:
		return fmt.Errorf("%s sent more than %d bytes", archive.URL, mostArchiveBytes)
	case hex.EncodeToString(sum.Sum(nil)) != strings.ToLower(want):
		return fmt.Errorf("%s does not match its %s digest", archive.URL, algorithm)
	}
	return nil
}

func unpack(file, url, into string) error {
	if strings.HasSuffix(url, ".zip") {
		return unzip(file, into)
	}
	return untar(file, into)
}

func untar(file, into string) error {
	f, err := os.Open(file)
	if err != nil {
		return err
	}
	defer f.Close()
	gz, err := gzip.NewReader(f)
	if err != nil {
		return err
	}
	r := tar.NewReader(gz)
	for {
		hdr, err := r.Next()
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			return err
		}
		switch hdr.Typeflag {
		case tar.TypeDir:
			err = mkdir(into, hdr.Name)
		case tar.TypeReg:
			err = place(into, hdr.Name, hdr.FileInfo().Mode().Perm(), r)
		default:
			err = fmt.Errorf("%s is neither a file nor a folder", hdr.Name)
		}
		if err != nil {
			return err
		}
	}
}

func unzip(file, into string) error {
	z, err := zip.OpenReader(file)
	if err != nil {
		return err
	}
	defer z.Close()
	for _, entry := range z.File {
		mode := entry.Mode()
		switch {
		case mode.IsDir():
			err = mkdir(into, entry.Name)
		case mode.IsRegular():
			var r io.ReadCloser
			if r, err = entry.Open(); err == nil {
				err = place(into, entry.Name, mode.Perm(), r)
				r.Close()
			}
		default:
			err = fmt.Errorf("%s is neither a file nor a folder", entry.Name)
		}
		if err != nil {
			return err
		}
	}
	return nil
}

func inside(into, name string) (string, error) {
	if !filepath.IsLocal(name) {
		return "", fmt.Errorf("%s is outside the archive", name)
	}
	return filepath.Join(into, name), nil
}

func mkdir(into, name string) error {
	path, err := inside(into, name)
	if err != nil {
		return err
	}
	return os.MkdirAll(path, 0o755)
}

func place(into, name string, perm os.FileMode, r io.Reader) error {
	path, err := inside(into, name)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	out, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, perm|0o200)
	if err != nil {
		return err
	}
	_, err = io.Copy(out, r)
	if closeErr := out.Close(); err == nil {
		err = closeErr
	}
	return err
}
