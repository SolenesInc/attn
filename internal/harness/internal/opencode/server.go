package opencode

import (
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
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/harness"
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

// serverLaunchScript keeps the password out of argv and PTY output and the stdio address out of PTY output: the
// server prints its address as one JSON line on stdout and exits when stdin, the PTY host's terminal, closes.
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

type server struct {
	profile  string
	terminal harness.TerminalID
	// ensureMu serializes starting, adopting and stopping the profile's server.
	ensureMu sync.Mutex
	mu       sync.Mutex
	at       endpoint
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
func (r *runtime) ensure(ctx context.Context, profile, configured string) (endpoint, error) {
	if profile == "" {
		return endpoint{}, errNoProfile
	}
	s := r.server(profile)
	s.ensureMu.Lock()
	defer s.ensureMu.Unlock()
	if at, ok := s.endpoint(); ok && r.running(ctx, s.terminal) {
		return at, nil
	}
	if r.running(ctx, s.terminal) {
		at, err := r.readEndpoint(profile)
		if err != nil {
			r.host.Logf("opencode: the server of profile %s in terminal %s left no address (%v); starting another", profile, s.terminal, err)
		} else if err := verify(ctx, at); err != nil {
			return endpoint{}, fmt.Errorf("the OpenCode server of profile %s does not answer: %w", profile, err)
		} else {
			r.terminals.Adopt(ctx, s.terminal)
			s.set(at)
			return at, nil
		}
	}
	if err := r.start(ctx, s, configured); err != nil {
		return endpoint{}, err
	}
	return r.await(ctx, s)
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
	var address struct {
		URL string `json:"url"`
	}
	if err := json.Unmarshal(data, &address); err != nil || address.URL == "" {
		return endpoint{}, fmt.Errorf("read the server's address: %q", strings.TrimSpace(string(data)))
	}
	return endpoint{URL: address.URL, Password: strings.TrimSpace(string(password))}, nil
}

func (r *runtime) start(ctx context.Context, s *server, configured string) error {
	if err := r.terminals.Remove(ctx, s.terminal); err != nil {
		return fmt.Errorf("clear the exited OpenCode server: %w", err)
	}
	binary, err := r.binary(configured)
	if err != nil {
		return err
	}
	dir := r.profileDir(s.profile)
	for _, d := range []string{r.dir(), dir} {
		if err := unixsock.EnsurePrivateDir(d); err != nil {
			return err
		}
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
	content, err := json.Marshal(map[string]any{"plugins": []string{r.observerDir()}})
	if err != nil {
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
		Env:        []string{"OPENCODE_DB=" + filepath.Join(dir, "opencode.db"), "OPENCODE_CONFIG_CONTENT=" + string(content)},
	}); err != nil {
		return fmt.Errorf("start the OpenCode server: %w", err)
	}
	r.host.Logf("opencode: started the server of profile %s in terminal %s", s.profile, s.terminal)
	return nil
}

func (r *runtime) await(ctx context.Context, s *server) (endpoint, error) {
	deadline := time.Now().Add(serverStartLimit)
	for {
		at, err := r.readEndpoint(s.profile)
		if err == nil {
			if err = verify(ctx, at); err == nil {
				s.set(at)
				r.warm(ctx, at)
				return at, nil
			}
		}
		if ctx.Err() != nil {
			return endpoint{}, ctx.Err()
		}
		if !r.running(ctx, s.terminal) {
			return endpoint{}, fmt.Errorf("the OpenCode server of profile %s exited before answering; run `opencode serve --stdio` yourself to see why", s.profile)
		}
		if time.Now().After(deadline) {
			return endpoint{}, fmt.Errorf("the OpenCode server of profile %s did not answer within %s: %w", s.profile, serverStartLimit, err)
		}
		select {
		case <-ctx.Done():
			return endpoint{}, ctx.Err()
		case <-time.After(25 * time.Millisecond):
		}
	}
}

// warm waits until a new server's model list stops growing: OpenCode loads its built-in providers first and the
// configured ones after, so a launch or a model list right after a start would miss them.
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
	if r.needed(profile) {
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
		r.host.Logf("opencode: stop the server of profile %s: %v", profile, err)
		return
	}
	s.set(endpoint{})
	r.host.Logf("opencode: stopped the server of profile %s; nothing uses it", profile)
}

func (r *runtime) needed(profile string) bool {
	for _, session := range r.host.Sessions().List() {
		if session.ProfileID == profile && r.launched(session.ID) {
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
	exited.set(endpoint{})
	if !answered || r.host.Life().Context().Err() != nil {
		return
	}
	views := r.viewsOf(exited.profile)
	if len(views) == 0 {
		return
	}
	r.host.Logf("opencode: the server of profile %s exited; relaunching its %d terminals on a new one", exited.profile, len(views))
	r.host.Life().Go("opencodeServerLost", func() { r.relaunch(views) })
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
		r.host.Logf("opencode: the server of profile %s exited while attn was down; relaunching its %d terminals", profile, len(views))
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
