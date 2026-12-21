package opencode

import (
	"bytes"
	"cmp"
	"context"
	"crypto/rand"
	"embed"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/server"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/unixsock"
)

const (
	serverTerminalPrefix = "opencode-server-"
	serverAgent          = "opencode-server"
	// serverStartLimit is a tripwire: an installed 2.5.1 server wrote its address in under a second.
	serverStartLimit = 30 * time.Second
	serverCallLimit  = 5 * time.Second
	// serverWarmLimit is a tripwire: a cold 2.5.1 server listed its configured providers within 1.7 s of its address
	// in 2 runs.
	serverWarmLimit = 5 * time.Second
	// serverWarmSettle: the configured providers came 0.4 to 0.7 s after the built-in ones in 2 runs of 2.5.1.
	serverWarmSettle = time.Second
)

const serverLaunchScript = `
umask 077
OPENCODE_SERVER_PASSWORD="$(cat "$1")"
export OPENCODE_SERVER_PASSWORD
address=$2
shift 2
exec "$@" > "$address"
`

//go:embed observer
var observer embed.FS

func serverTerminal(profile string) harness.TerminalID {
	return server.TerminalID(serverTerminalPrefix, profile)
}

func runsServer(t harness.TerminalID) bool {
	return strings.HasPrefix(string(t), serverTerminalPrefix)
}

var (
	errServerDied     = errors.New("server exited")
	errServerReplaced = errors.New("server replaced")
)

type serverEntry struct {
	inst     *server.Instance
	profile  string
	terminal harness.TerminalID
	mu       sync.Mutex
	at       endpoint
	warmed   chan struct{}
}

func (r *runtime) acquireHold(s *serverEntry) func() {
	return s.inst.AcquireLease(func() {
		r.idleSoon(s.profile)
		r.sup.ReconcileWhenQuiet(s.profile)
	})
}

func (s *serverEntry) held() bool { return s.inst.HasLeases() }

func (s *serverEntry) endpoint() (endpoint, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.at, s.at.URL != ""
}

func (s *serverEntry) set(at endpoint) {
	s.mu.Lock()
	s.at = at
	s.mu.Unlock()
	s.inst.UpdateApplied(func(sp *server.Spec) {
		sp.Binary = at.Binary
		sp.ConfigHash = at.Config
	})
}

func (s *serverEntry) servesGen(gen uint64, at endpoint) bool {
	if !s.inst.IsGen(gen) {
		return false
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.at.URL != "" && s.at.URL == at.URL && s.at.Password == at.Password
}

func (s *serverEntry) isCurrentGen(gen uint64) bool { return s.inst.IsGen(gen) }

func (s *serverEntry) clear(cause error) {
	s.mu.Lock()
	s.at = endpoint{}
	s.warmed = nil
	s.mu.Unlock()
	s.inst.Clear(cause)
}

func (r *runtime) connected(s *serverEntry, at endpoint) {
	s.mu.Lock()
	s.warmed = nil
	s.at = at
	s.mu.Unlock()
	applied := server.Spec{Binary: at.Binary, ConfigHash: at.Config}
	if s.profile == machineScope {
		s.inst.Connect(errServerReplaced, applied)
		s.inst.ClearRefusal(r.sup.RefusalKey(applied))
		return
	}
	gen, ctx := s.inst.Advance(r.host.Life().Context(), errServerReplaced, applied)
	s.inst.ClearRefusal(r.sup.RefusalKey(applied))
	if !r.host.Life().Go("opencodeServerEvents", func() { r.follow(ctx, s, at, gen) }) {
		s.inst.CancelGeneration(errStopping)
	}
}

func (s *serverEntry) released() {
	s.clear(errServerReplaced)
}

func (r *runtime) dir() string { return filepath.Join(r.host.DataDir(), "opencode") }

func (r *runtime) profileDir(profile string) string {
	return filepath.Join(r.dir(), server.ProfileKey(profile))
}

func (r *runtime) observerDir() string { return filepath.Join(r.dir(), "observer") }

func (r *runtime) server(profile string) *serverEntry {
	r.mu.Lock()
	defer r.mu.Unlock()
	s := r.servers[profile]
	if s == nil {
		inst := r.sup.Instance(profile)
		s = &serverEntry{inst: inst, profile: profile, terminal: inst.Terminal}
		r.servers[profile] = s
	}
	return s
}

func (r *runtime) desiredSpec(profile string) (server.Spec, bool) {
	binary, err := r.binary("")
	if err != nil {
		return server.Spec{}, false
	}
	s := r.server(profile)
	return server.Spec{Binary: binary, ConfigHash: server.Digest(r.serverEnv(s)...)}, true
}

func (r *runtime) swapDrifted(inst *server.Instance, desired server.Spec, now bool) error {
	s := r.server(inst.Profile)
	inst.EnsureMu.Lock()
	defer inst.EnsureMu.Unlock()
	if !now && (inst.HasLeases() || r.hasSession(inst.Profile)) {
		return nil
	}
	if !now && !inst.Drifted(desired) && !inst.Restart().Requested {
		return nil
	}
	ctx, cancel := context.WithTimeout(context.Background(), serverCallLimit)
	defer cancel()
	if !r.sup.Running(ctx, inst.Terminal) {
		s.clear(errServerReplaced)
		inst.ClearRequested()
		return nil
	}
	for _, t := range r.viewsOf(inst.Profile) {
		r.closeView(t)
	}
	if err := r.terminals.Remove(ctx, inst.Terminal); err != nil {
		return err
	}
	s.clear(errServerReplaced)
	inst.ClearRequested()
	r.host.Logf("opencode: stopped the drifted server of profile %s once quiet; the next session starts %s with attn's current configuration", profileLabel(inst.Profile), desired.Binary)
	return nil
}

func (r *runtime) ensure(ctx context.Context, profile, configured string, user harness.SessionID) (endpoint, error) {
	at, _, err := r.ensureLocked(ctx, profile, configured, user, false)
	return at, err
}

func (r *runtime) ensureHeld(ctx context.Context, profile, configured string, user harness.SessionID) (endpoint, func(), error) {
	return r.ensureLocked(ctx, profile, configured, user, true)
}

func (r *runtime) reloadServer(ctx context.Context, s *serverEntry) error {
	s.inst.EnsureMu.Lock()
	at, up, err := r.live(ctx, s)
	if err != nil || !up {
		s.inst.EnsureMu.Unlock()
		return err
	}
	release := r.acquireHold(s)
	s.inst.EnsureMu.Unlock()
	defer release()
	reloadCtx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	if err := at.reload(reloadCtx); err != nil {
		return err
	}
	s.mu.Lock()
	if s.at == at {
		s.warmed = nil
	}
	s.mu.Unlock()
	return nil
}

func (r *runtime) reloadModels(ctx context.Context, profile string) error {
	if profile != "" {
		return r.reloadServer(ctx, r.server(profile))
	}
	r.mu.Lock()
	servers := make([]*serverEntry, 0, len(r.servers))
	for p, s := range r.servers {
		if p != machineScope {
			servers = append(servers, s)
		}
	}
	r.mu.Unlock()
	for _, s := range servers {
		if err := r.reloadServer(ctx, s); err != nil {
			r.host.Logf("opencode: reload configuration of profile %s's server: %v", profileLabel(s.profile), err)
		}
	}
	return nil
}

func (r *runtime) reachHeld(ctx context.Context, profile string) (endpoint, func(), error) {
	if profile == "" {
		return endpoint{}, func() {}, errNoProfile
	}
	s := r.server(profile)
	s.inst.EnsureMu.Lock()
	if at, ok := s.endpoint(); ok && r.running(ctx, s.terminal) {
		release := r.acquireHold(s)
		s.inst.EnsureMu.Unlock()
		return at, release, nil
	}
	s.inst.EnsureMu.Unlock()
	return r.ensureHeld(ctx, profile, "", "")
}

func (r *runtime) ensureLocked(ctx context.Context, profile, configured string, user harness.SessionID, hold bool) (endpoint, func(), error) {
	if !r.serves(profile) {
		return endpoint{}, func() {}, errOff
	}
	if profile == "" {
		return endpoint{}, func() {}, errNoProfile
	}
	binary, err := r.binary(configured)
	if err != nil {
		return endpoint{}, func() {}, err
	}
	s := r.server(profile)
	s.inst.EnsureMu.Lock()
	defer s.inst.EnsureMu.Unlock()
	at, live, err := r.live(ctx, s)
	if err != nil {
		return endpoint{}, func() {}, err
	}
	if live && at.Binary == "" {
		at.Binary = binary
		s.set(at)
	}
	desired := server.Spec{Binary: binary, ConfigHash: server.Digest(r.serverEnv(s)...)}
	if live && (at.Binary != desired.Binary || at.Config != desired.ConfigHash) {
		if r.usedBesides(s, user) {
			r.host.Logf("opencode: the server of profile %s keeps %s and its configuration until no other session uses it; %s waits", profileLabel(profile), at.Binary, binary)
			if hold {
				return at, r.acquireHold(s), nil
			}
			return at, func() {}, nil
		}
		r.host.Logf("opencode: replacing the server of profile %s, which runs %s, with %s and attn's current configuration", profileLabel(profile), at.Binary, binary)
		s.clear(errServerReplaced)
		live = false
	}
	if !live {
		if err := r.start(ctx, s, binary); err != nil {
			return endpoint{}, func() {}, err
		}
		at, err = r.await(ctx, s)
		if err != nil {
			r.idleSoon(profile)
			return endpoint{}, func() {}, err
		}
	}
	if hold {
		return at, r.acquireHold(s), nil
	}
	return at, func() {}, nil
}

func (r *runtime) live(ctx context.Context, s *serverEntry) (endpoint, bool, error) {
	if !r.running(ctx, s.terminal) {
		return endpoint{}, false, nil
	}
	if at, ok := s.endpoint(); ok {
		return at, true, nil
	}
	at, err := r.readEndpoint(s.profile)
	if err != nil {
		r.host.Logf("opencode: the server of profile %s in terminal %s left no address (%v); starting another", profileLabel(s.profile), s.terminal, err)
		return endpoint{}, false, nil
	}
	if err := verify(ctx, at); err != nil {
		return endpoint{}, false, fmt.Errorf("the OpenCode server of profile %s does not answer: %w", profileLabel(s.profile), err)
	}
	r.terminals.Adopt(ctx, s.terminal)
	r.connected(s, at)
	r.sweep(ctx, s, at)
	return at, true, nil
}

func (r *runtime) usedBesides(s *serverEntry, user harness.SessionID) bool {
	if s.held() {
		return true
	}
	for _, session := range r.host.Sessions().List() {
		if session.ProfileID == s.profile && session.ID != user && r.launched(session.ID) && !r.host.Sessions().Remote(session.ID) {
			return true
		}
	}
	return false
}

func (r *runtime) running(ctx context.Context, t harness.TerminalID) bool {
	return r.sup.Running(ctx, t)
}

func verify(ctx context.Context, at endpoint) error {
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	return at.call(ctx, http.MethodGet, "/api/session", nil, nil, nil)
}

func (r *runtime) readEndpoint(profile string) (endpoint, error) {
	dir := r.profileDir(profile)
	password, err := os.ReadFile(filepath.Join(dir, "password"))
	if err != nil {
		return endpoint{}, err
	}
	data, err := os.ReadFile(filepath.Join(dir, "address.json"))
	if err != nil {
		return endpoint{}, err
	}
	binary, err := os.ReadFile(filepath.Join(dir, "binary"))
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return endpoint{}, err
	}
	config, err := server.ReadConfigHash(filepath.Join(dir, "config"))
	if err != nil {
		return endpoint{}, err
	}
	var address struct {
		URL string `json:"url"`
	}
	if err := json.Unmarshal(data, &address); err != nil || address.URL == "" {
		return endpoint{}, fmt.Errorf("read the server's address: %q", strings.TrimSpace(string(data)))
	}
	return endpoint{URL: address.URL, Password: strings.TrimSpace(string(password)), Binary: string(binary), Config: config}, nil
}

func (r *runtime) start(ctx context.Context, s *serverEntry, binary string) error {
	if err := r.terminals.Remove(ctx, s.terminal); err != nil {
		return fmt.Errorf("clear the previous OpenCode server: %w", err)
	}
	dir := r.profileDir(s.profile)
	for _, d := range []string{r.dir(), dir, filepath.Join(dir, "state")} {
		if err := unixsock.EnsurePrivateDir(d); err != nil {
			return err
		}
	}
	if err := r.bootstrap(ctx, dir, binary); err != nil {
		return fmt.Errorf("prepare the OpenCode database of profile %s: %w", profileLabel(s.profile), err)
	}
	if err := r.writeObserver(); err != nil {
		return fmt.Errorf("write attn's OpenCode view observer: %w", err)
	}
	if err := os.Remove(filepath.Join(dir, "address.json")); err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	secret := make([]byte, 32)
	if _, err := rand.Read(secret); err != nil {
		return err
	}
	if err := os.WriteFile(filepath.Join(dir, "password"), []byte(base64.RawURLEncoding.EncodeToString(secret)), 0o600); err != nil {
		return err
	}
	if err := os.WriteFile(filepath.Join(dir, "binary"), []byte(binary), 0o600); err != nil {
		return err
	}
	env := r.serverEnv(s)
	if err := server.WriteConfigHash(filepath.Join(dir, "config"), server.Digest(env...)); err != nil {
		return err
	}
	argv := []string{"/bin/sh", "-c", serverLaunchScript, "attn-opencode-server", filepath.Join(dir, "password"), filepath.Join(dir, "address.json"),
		binary, "serve", "--stdio", "--hostname", "127.0.0.1", "--port", "0"}
	if err := r.terminals.Start(ctx, harness.TerminalSpec{
		ID:         s.terminal,
		Agent:      serverAgent,
		Label:      "OpenCode server",
		Dir:        dir,
		Executable: binary,
		Argv:       argv,
		Env:        env,
	}); err != nil {
		return fmt.Errorf("start the OpenCode server: %w", err)
	}
	r.host.Logf("opencode: started the server of profile %s in terminal %s", profileLabel(s.profile), s.terminal)
	return nil
}

func (r *runtime) serverEnv(s *serverEntry) []string {
	config, env := map[string]any{"plugins": []string{r.observerDir()}}, []string{"OPENCODE_DB=" + filepath.Join(r.profileDir(s.profile), "opencode.db")}
	if s.profile != machineScope {
		config["mcp"] = map[string]any{"servers": r.mcpServers(s.profile)}
		env = append(env, ProfileEnv+"="+s.profile)
	}
	content, _ := json.Marshal(config)
	return append(env, "OPENCODE_CONFIG_CONTENT="+string(content))
}

type userEnv map[string]string

func (r *runtime) userEnv() userEnv {
	user := userEnv{}
	for _, entry := range append(os.Environ(), r.host.LoginEnv()...) {
		if key, value, ok := strings.Cut(entry, "="); ok {
			user[key] = value
		}
	}
	return user
}

func (u userEnv) data() string {
	return cmp.Or(u["XDG_DATA_HOME"], filepath.Join(u["HOME"], ".local", "share"))
}

func (u userEnv) state() string {
	return cmp.Or(u["XDG_STATE_HOME"], filepath.Join(u["HOME"], ".local", "state"))
}

func (r *runtime) viewDirs(profile string) []string {
	user := r.userEnv()
	return []string{
		"XDG_STATE_HOME=" + filepath.Join(r.profileDir(profile), "state"),
		"MISE_STATE_DIR=" + cmp.Or(user["MISE_STATE_DIR"], filepath.Join(user.state(), "mise")),
	}
}

func (r *runtime) bootstrap(ctx context.Context, dir, binary string) error {
	db := filepath.Join(dir, "opencode.db")
	if _, err := os.Stat(db); !errors.Is(err, os.ErrNotExist) {
		return err
	}
	staging := filepath.Join(dir, "bootstrap")
	if err := os.RemoveAll(staging); err != nil {
		return err
	}
	if err := unixsock.EnsurePrivateDir(staging); err != nil {
		return err
	}
	defer os.RemoveAll(staging)
	address, err := os.OpenFile(filepath.Join(staging, "address.json"), os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o600)
	if err != nil {
		return err
	}
	defer address.Close()
	secret := make([]byte, 32)
	if _, err := rand.Read(secret); err != nil {
		return err
	}
	user := r.userEnv()
	cmd := exec.Command(binary, "serve", "--stdio", "--hostname", "127.0.0.1", "--port", "0")
	cmd.Dir = staging
	cmd.Env = launchenv.MergeEnvironment(launchenv.MergeEnvironment(os.Environ(), r.host.LoginEnv()), []string{
		"XDG_DATA_HOME=" + filepath.Join(staging, "data"),
		"MISE_DATA_DIR=" + cmp.Or(user["MISE_DATA_DIR"], filepath.Join(user.data(), "mise")),
		"AQUA_ROOT_DIR=" + cmp.Or(user["AQUA_ROOT_DIR"], filepath.Join(user.data(), "aquaproj-aqua")),
		"OPENCODE_DB=" + filepath.Join(staging, "opencode.db"),
		"OPENCODE_SERVER_PASSWORD=" + base64.RawURLEncoding.EncodeToString(secret),
	})
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	refusal := &bytes.Buffer{}
	cmd.Stdout, cmd.Stderr = address, refusal
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	if err := cmd.Start(); err != nil {
		return err
	}
	exited := make(chan error, 1)
	if !r.host.Life().Go("opencodeBootstrapWait", func() { exited <- cmd.Wait() }) {
		_ = syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
		return errStopping
	}
	ctx, cancel := context.WithTimeout(ctx, serverStartLimit)
	defer cancel()
	for answered := false; !answered; {
		select {
		case err := <-exited:
			return fmt.Errorf("OpenCode exited before it opened its database (%v): %s", err, server.LastLine(refusal.String()))
		case <-ctx.Done():
			_ = syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
			<-exited
			return fmt.Errorf("OpenCode did not open its database within %s: %w", serverStartLimit, ctx.Err())
		case <-time.After(25 * time.Millisecond):
		}
		printed, err := os.ReadFile(filepath.Join(staging, "address.json"))
		answered = err == nil && bytes.HasSuffix(printed, []byte("\n"))
	}
	_ = stdin.Close()
	select {
	case err := <-exited:
		if err != nil {
			return fmt.Errorf("OpenCode did not close its database cleanly (%v): %s", err, server.LastLine(refusal.String()))
		}
	case <-ctx.Done():
		_ = syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
		<-exited
		return fmt.Errorf("OpenCode did not exit within %s after attn closed its input", serverStartLimit)
	}
	if _, err := os.Stat(filepath.Join(staging, "opencode.db")); err != nil {
		return fmt.Errorf("OpenCode exited without creating its database: %w", err)
	}
	for _, suffix := range []string{"-wal", "-shm", ""} {
		if err := os.Rename(filepath.Join(staging, "opencode.db"+suffix), db+suffix); err != nil && (suffix == "" || !errors.Is(err, os.ErrNotExist)) {
			return err
		}
	}
	return nil
}

func (r *runtime) await(ctx context.Context, s *serverEntry) (endpoint, error) {
	deadline := time.Now().Add(serverStartLimit)
	for {
		at, err := r.readEndpoint(s.profile)
		if err == nil {
			if err = verify(ctx, at); err == nil {
				r.connected(s, at)
				r.sweep(ctx, s, at)
				return at, nil
			}
		}
		if ctx.Err() != nil {
			return endpoint{}, ctx.Err()
		}
		if !r.running(ctx, s.terminal) {
			return endpoint{}, fmt.Errorf("the OpenCode server of profile %s exited before answering; run `opencode serve --stdio` yourself to see why", profileLabel(s.profile))
		}
		if time.Now().After(deadline) {
			return endpoint{}, fmt.Errorf("the OpenCode server of profile %s did not answer within %s: %w", profileLabel(s.profile), serverStartLimit, err)
		}
		select {
		case <-ctx.Done():
			return endpoint{}, ctx.Err()
		case <-time.After(25 * time.Millisecond):
		}
	}
}

func (r *runtime) sweep(ctx context.Context, s *serverEntry, at endpoint) {
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	if err := sweepCalls(ctx, at); err != nil {
		r.host.Logf("opencode: could not delete the model calls a stopped daemon left on the server of profile %s: %v", profileLabel(s.profile), err)
	}
}

func (r *runtime) warm(ctx context.Context, s *serverEntry, at endpoint) {
	s.mu.Lock()
	if s.at != at {
		s.mu.Unlock()
		return
	}
	if warmed := s.warmed; warmed != nil {
		s.mu.Unlock()
		select {
		case <-ctx.Done():
		case <-warmed:
		}
		return
	}
	warmed := make(chan struct{})
	s.warmed = warmed
	defer close(warmed)
	s.mu.Unlock()

	ctx, cancel := context.WithTimeout(ctx, serverWarmLimit)
	defer cancel()
	listed, since := 0, time.Now()
	for ctx.Err() == nil {
		models, err := at.models(ctx)
		if err != nil {
			return
		}
		if len(models) != listed {
			listed, since = len(models), time.Now()
		} else if listed > 0 && time.Since(since) >= serverWarmSettle {
			return
		}
		select {
		case <-ctx.Done():
		case <-time.After(100 * time.Millisecond):
		}
	}
}

func (r *runtime) writeObserver() error {
	dir := r.observerDir()
	if err := unixsock.EnsurePrivateDir(dir); err != nil {
		return err
	}
	return fs.WalkDir(observer, "observer", func(path string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		data, err := observer.ReadFile(path)
		if err != nil {
			return err
		}
		target := filepath.Join(dir, filepath.Base(path))
		if current, err := os.ReadFile(target); err == nil && string(current) == string(data) {
			return nil
		}
		staging := target + ".new"
		if err := os.WriteFile(staging, data, 0o600); err != nil {
			return err
		}
		return os.Rename(staging, target)
	})
}

func (r *runtime) release(profile string) {
	r.mu.Lock()
	s := r.servers[profile]
	r.mu.Unlock()
	if s == nil {
		return
	}
	s.inst.EnsureMu.Lock()
	defer s.inst.EnsureMu.Unlock()
	if r.hasSession(profile) {
		return
	}
	defer pausepoint.At(pausepoint.OpenCodeServerIdle)
	if s.held() {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), serverCallLimit)
	defer cancel()
	if !r.running(ctx, s.terminal) {
		return
	}
	for _, t := range r.viewsOf(profile) {
		r.closeView(t)
	}
	if err := r.terminals.Remove(ctx, s.terminal); err != nil {
		r.host.Logf("opencode: stop the server of profile %s: %v", profileLabel(profile), err)
		return
	}
	s.released()
	r.host.Logf("opencode: stopped the server of profile %s; nothing uses it", profileLabel(profile))
}

func (r *runtime) serves(profile string) bool {
	return r.enabled() || r.hasSession(profile)
}

func (r *runtime) hasSession(profile string) bool {
	for _, session := range r.host.Sessions().List() {
		if session.ProfileID == profile && r.launched(session.ID) && !r.host.Sessions().Remote(session.ID) {
			return true
		}
	}
	return false
}

func (r *runtime) viewsOf(profile string) []harness.TerminalID {
	r.mu.Lock()
	defer r.mu.Unlock()
	var terminals []harness.TerminalID
	for t, v := range r.views {
		if v.profile == profile {
			terminals = append(terminals, t)
		}
	}
	return terminals
}

func (r *runtime) launched(id harness.SessionID) bool {
	agent, kind, lifetime := r.host.Sessions().Lifetime(id)
	return agent == ID && kind == harness.Terminal && lifetime == harness.InServer
}

func (r *runtime) serverExited(t harness.TerminalID, e harness.Exited) {
	inst := r.sup.ByTerminal(t)
	var exited *serverEntry
	if inst != nil {
		inst.MarkExited()
		exited = r.server(inst.Profile)
	}
	answered := false
	if exited != nil {
		exited.inst.EnsureMu.Lock()
		defer exited.inst.EnsureMu.Unlock()
		_, answered = exited.endpoint()
	}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	if r.running(ctx, t) {
		return
	}
	if err := r.terminals.RemoveExited(ctx, t, e); err != nil {
		r.host.Logf("opencode: remove the exited server terminal %s: %v", t, err)
	}
	if exited == nil {
		return
	}
	exited.clear(errServerDied)
	if !answered || r.host.Life().Context().Err() != nil {
		return
	}
	views := r.viewsOf(exited.profile)
	if len(views) == 0 {
		return
	}
	r.host.Logf("opencode: the server of profile %s exited; relaunching its %d terminals on a new one", profileLabel(exited.profile), len(views))
	r.host.Life().Go("opencodeServerLost", func() { r.relaunch(views) })
}

func (r *runtime) serverMissing(ctx context.Context, profile string) {
	live := r.terminals.Live(ctx)
	shown := map[harness.SessionID]bool{}
	if views, err := r.host.Records().TerminalViews(linkKind); err == nil {
		for _, v := range views {
			if v.Profile != profile {
				continue
			}
			if _, ok := live[v.Terminal]; !ok {
				continue
			}
			if session, ok := r.host.Sessions().Showing(v.Terminal); ok {
				shown[session] = true
			}
		}
	}
	for _, session := range r.host.Sessions().List() {
		if session.ProfileID != profile || !r.launched(session.ID) || r.host.Sessions().Remote(session.ID) || !inTurn(session.State) || shown[session.ID] {
			continue
		}
		now := time.Now()
		r.host.Events().Turn(harness.FromSession(session.ID), now, harness.TurnEvent{
			Turn:     harness.TurnAborted,
			Inferred: true,
			Detail:   "OpenCode's server stopped during the turn; nothing it was doing was run again",
		})
		r.host.Events().Turn(harness.FromSession(session.ID), now, harness.TurnEvent{
			Turn:     harness.TurnEnded,
			Status:   true,
			Inferred: true,
		})
	}
}

func (r *runtime) relaunchOrphans(ctx context.Context) {
	byProfile := map[string][]harness.TerminalID{}
	r.mu.Lock()
	for t, v := range r.views {
		byProfile[v.profile] = append(byProfile[v.profile], t)
	}
	r.mu.Unlock()
	for profile, views := range byProfile {
		if r.running(ctx, serverTerminal(profile)) {
			continue
		}
		r.host.Logf("opencode: the server of profile %s exited while attn was down; relaunching its %d terminals", profileLabel(profile), len(views))
		r.host.Life().Go("opencodeServerLost", func() { r.relaunch(views) })
	}
}

func (r *runtime) relaunch(terminals []harness.TerminalID) {
	for _, t := range terminals {
		session, shown := r.host.Sessions().Showing(t)
		if !shown {
			continue
		}
		info, supported, err := r.terminals.Info(context.Background(), t)
		if !supported {
			continue
		}
		if err == nil {
			err = r.host.Sessions().Reload(session, int(info.Cols), int(info.Rows))
		}
		if err != nil {
			r.host.Logf("opencode: relaunch terminal %s after its server exited: %v", t, err)
			r.host.Sessions().LaunchUnconfirmed(session, fmt.Sprintf("OpenCode's server exited and attn could not relaunch this terminal: %v", err))
		}
	}
}
