package opencode

import (
	"bytes"
	"cmp"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"embed"
	"encoding/base64"
	"encoding/hex"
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

func profileKey(profile string) string {
	sum := sha256.Sum256([]byte(profile))
	return hex.EncodeToString(sum[:4])
}

func serverTerminal(profile string) harness.TerminalID {
	return harness.TerminalID(serverTerminalPrefix + profileKey(profile))
}

func runsServer(t harness.TerminalID) bool {
	return strings.HasPrefix(string(t), serverTerminalPrefix)
}

var (
	errServerDied     = errors.New("server exited")
	errServerReplaced = errors.New("server replaced")
)

type server struct {
	profile  string
	terminal harness.TerminalID
	ensureMu sync.Mutex
	mu       sync.Mutex
	at       endpoint
	gen      uint64
	// unfollow stops the follower of the server at gen.
	unfollow context.CancelCauseFunc
	// calls counts the callers holding the server against stopping or replacement.
	calls int
}

func (r *runtime) acquireHold(s *server) func() {
	s.mu.Lock()
	s.calls++
	s.mu.Unlock()
	return sync.OnceFunc(func() {
		s.mu.Lock()
		s.calls--
		s.mu.Unlock()
		r.idleSoon(s.profile)
	})
}

func (s *server) held() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.calls > 0
}

func (s *server) endpoint() (endpoint, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.at, s.at.URL != ""
}

func (s *server) set(at endpoint) {
	s.mu.Lock()
	s.at = at
	s.mu.Unlock()
}

func (s *server) servesGen(gen uint64, at endpoint) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.gen == gen && s.at.URL != "" && s.at.URL == at.URL && s.at.Password == at.Password
}

func (s *server) isCurrentGen(gen uint64) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.gen == gen
}

func (s *server) stopFollowerLocked(cause error) {
	if s.unfollow != nil {
		s.unfollow(cause)
		s.unfollow = nil
	}
}

func (s *server) clear(cause error) {
	s.mu.Lock()
	s.at = endpoint{}
	s.stopFollowerLocked(cause)
	s.mu.Unlock()
}

// connected records the server answering at at and follows its events for the profile's sessions. The follower of a
// server that died ends the turns it held when it finds the server gone.
func (r *runtime) connected(s *server, at endpoint) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.stopFollowerLocked(errServerReplaced)
	s.gen++
	gen := s.gen
	s.at = at
	if s.profile == machineScope {
		return
	}
	ctx, cancel := context.WithCancelCause(r.host.Life().Context())
	s.unfollow = cancel
	if !r.host.Life().Go("opencodeServerEvents", func() { r.follow(ctx, s, at, gen) }) {
		cancel(errStopping)
		s.unfollow = nil
	}
}

// released forgets the server it stopped, whose sessions are gone, so its follower reports nothing.
func (s *server) released() {
	s.clear(errServerReplaced)
}

func (r *runtime) dir() string { return filepath.Join(r.host.DataDir(), "opencode") }

func (r *runtime) profileDir(profile string) string {
	return filepath.Join(r.dir(), profileKey(profile))
}

func (r *runtime) observerDir() string { return filepath.Join(r.dir(), "observer") }

func (r *runtime) server(profile string) *server {
	r.mu.Lock()
	defer r.mu.Unlock()
	s := r.servers[profile]
	if s == nil {
		s = &server{profile: profile, terminal: serverTerminal(profile)}
		r.servers[profile] = s
	}
	return s
}

// ensure returns the profile's live server, adopting one the PTY host kept across a daemon restart or starting one.
func (r *runtime) ensure(ctx context.Context, profile, configured string, user harness.SessionID) (endpoint, error) {
	at, _, err := r.ensureLocked(ctx, profile, configured, user, false)
	return at, err
}

// ensureHeld returns the profile's live server held against release and replacement until release is called.
func (r *runtime) ensureHeld(ctx context.Context, profile, configured string, user harness.SessionID) (endpoint, func(), error) {
	return r.ensureLocked(ctx, profile, configured, user, true)
}

// reachHeld returns the profile's running server held against release, whatever executable it runs, or starts one.
func (r *runtime) reachHeld(ctx context.Context, profile string) (endpoint, func(), error) {
	if profile == "" {
		return endpoint{}, func() {}, errNoProfile
	}
	s := r.server(profile)
	s.ensureMu.Lock()
	if at, ok := s.endpoint(); ok && r.running(ctx, s.terminal) {
		release := r.acquireHold(s)
		s.ensureMu.Unlock()
		return at, release, nil
	}
	s.ensureMu.Unlock()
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
	s.ensureMu.Lock()
	defer s.ensureMu.Unlock()
	at, live, err := r.live(ctx, s)
	if err != nil {
		return endpoint{}, func() {}, err
	}
	if live && at.Binary == "" {
		at.Binary = binary
		s.set(at)
	}
	config := digest(r.serverEnv(s))
	if live && (at.Binary != binary || at.Config != config) {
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

func (r *runtime) live(ctx context.Context, s *server) (endpoint, bool, error) {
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

func (r *runtime) usedBesides(s *server, user harness.SessionID) bool {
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
	if _, live := r.terminals.Live(ctx)[t]; !live {
		return false
	}
	if info, supported, err := r.terminals.Info(ctx, t); supported {
		return err == nil && info.Running
	}
	return true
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
	config, err := os.ReadFile(filepath.Join(dir, "config"))
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return endpoint{}, err
	}
	var address struct {
		URL string `json:"url"`
	}
	if err := json.Unmarshal(data, &address); err != nil || address.URL == "" {
		return endpoint{}, fmt.Errorf("read the server's address: %q", strings.TrimSpace(string(data)))
	}
	return endpoint{URL: address.URL, Password: strings.TrimSpace(string(password)), Binary: string(binary), Config: string(config)}, nil
}

func (r *runtime) start(ctx context.Context, s *server, binary string) error {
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
	if err := os.WriteFile(filepath.Join(dir, "config"), []byte(digest(env)), 0o600); err != nil {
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

// serverEnv is the environment a profile's server starts with: its database, its profile, and attn's configuration with its tools and the plugins' MCP servers.
func (r *runtime) serverEnv(s *server) []string {
	config, env := map[string]any{"plugins": []string{r.observerDir()}}, []string{"OPENCODE_DB=" + filepath.Join(r.profileDir(s.profile), "opencode.db")}
	if s.profile != machineScope {
		config["mcp"] = map[string]any{"servers": r.mcpServers(s.profile)}
		env = append(env, ProfileEnv+"="+s.profile)
	}
	content, _ := json.Marshal(config)
	return append(env, "OPENCODE_CONFIG_CONTENT="+string(content))
}

func digest(env []string) string {
	sum := sha256.Sum256([]byte(strings.Join(env, "\x00")))
	return hex.EncodeToString(sum[:])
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
			return fmt.Errorf("OpenCode exited before it opened its database (%v): %s", err, lastLine(refusal.String()))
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
			return fmt.Errorf("OpenCode did not close its database cleanly (%v): %s", err, lastLine(refusal.String()))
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

func lastLine(text string) string {
	lines := strings.Split(strings.TrimSpace(text), "\n")
	return strings.TrimSpace(lines[len(lines)-1])
}

func (r *runtime) await(ctx context.Context, s *server) (endpoint, error) {
	deadline := time.Now().Add(serverStartLimit)
	for {
		at, err := r.readEndpoint(s.profile)
		if err == nil {
			if err = verify(ctx, at); err == nil {
				r.connected(s, at)
				r.sweep(ctx, s, at)
				r.warm(ctx, at)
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

func (r *runtime) sweep(ctx context.Context, s *server, at endpoint) {
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	if err := sweepCalls(ctx, at); err != nil {
		r.host.Logf("opencode: could not delete the model calls a stopped daemon left on the server of profile %s: %v", profileLabel(s.profile), err)
	}
}

func (r *runtime) warm(ctx context.Context, at endpoint) {
	deadline := time.Now().Add(serverWarmLimit)
	listed, since := 0, time.Now()
	for time.Now().Before(deadline) && ctx.Err() == nil {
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

// release stops the profile's server once no view and no session of the profile uses it.
func (r *runtime) release(profile string) {
	r.mu.Lock()
	s := r.servers[profile]
	r.mu.Unlock()
	if s == nil {
		return
	}
	s.ensureMu.Lock()
	defer s.ensureMu.Unlock()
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

// serves is whether profile may run its server: while OpenCode terminals are on, or while the profile holds an
// OpenCode terminal, so turning them off stops new conversations and keeps the ones attn holds.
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
	r.mu.Lock()
	var exited *server
	for _, s := range r.servers {
		if s.terminal == t {
			exited = s
		}
	}
	r.mu.Unlock()
	answered := false
	if exited != nil {
		exited.ensureMu.Lock()
		defer exited.ensureMu.Unlock()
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

// relaunchOrphans relaunches the terminals of each profile whose server exited while attn was down.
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

// relaunch reloads the session each terminal shows, so its OpenCode interface attaches to the profile's new server.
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
