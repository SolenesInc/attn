package opencode

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"sync"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/unixsock"
)

const (
	linkKind     = "opencode-server"
	launchHeader = "X-Attn-Launch"
	// maxParents is a tripwire: OpenCode nests a subagent one level under the conversation that started it.
	maxParents = 8
)

var (
	errStopping       = errors.New("attn is stopping")
	errStale          = errors.New("this report comes from an OpenCode interface attn has since relaunched")
	errNestingTooDeep = errors.New("conversation nests deeper than allowed")
)

type view struct {
	terminal harness.TerminalID
	profile  string
	socket   string
	server   *http.Server
	reports  sync.Mutex
	launch   string
	shows    string
}

func (r *runtime) socketDir() string {
	sum := sha256.Sum256([]byte(r.host.DataDir()))
	return filepath.Join("/tmp", "attn-oc-"+hex.EncodeToString(sum[:8]))
}

func viewKey(t harness.TerminalID) string {
	sum := sha256.Sum256([]byte(t))
	return hex.EncodeToString(sum[:8])
}

func (r *runtime) viewSocket(t harness.TerminalID) string {
	return filepath.Join(r.socketDir(), "v-"+viewKey(t)+".sock")
}

func (r *runtime) launchFile(t harness.TerminalID) string {
	return filepath.Join(r.dir(), "launches", viewKey(t))
}

func (r *runtime) newLaunch(t harness.TerminalID) (string, error) {
	secret := make([]byte, 16)
	if _, err := rand.Read(secret); err != nil {
		return "", err
	}
	launch := hex.EncodeToString(secret)
	if err := unixsock.EnsurePrivateDir(filepath.Dir(r.launchFile(t))); err != nil {
		return "", err
	}
	staging := r.launchFile(t) + ".new"
	if err := os.WriteFile(staging, []byte(launch), 0o600); err != nil {
		return "", err
	}
	return launch, os.Rename(staging, r.launchFile(t))
}

func (r *runtime) savedLaunch(t harness.TerminalID) string {
	launch, err := os.ReadFile(r.launchFile(t))
	if err != nil {
		r.host.Logf("opencode: the launch of terminal %s is unknown (%v); its reports are dropped until it relaunches", t, err)
	}
	return string(launch)
}

// openView listens for the reports of the view observer in terminal t, whose launch shows conversation.
func (r *runtime) openView(t harness.TerminalID, profile, conversation, launch string) (string, error) {
	r.viewMu.Lock()
	defer r.viewMu.Unlock()
	r.mu.Lock()
	if v := r.views[t]; v != nil {
		profileChanged := v.profile != profile
		v.profile, v.launch = profile, launch
		if conversation != "" {
			v.shows = conversation
		}
		socket := v.socket
		r.mu.Unlock()
		if profileChanged {
			if err := r.host.Records().SaveTerminalView(harness.TerminalView{Terminal: t, Kind: linkKind, Profile: profile}); err != nil {
				return "", err
			}
		}
		return socket, nil
	}
	r.mu.Unlock()
	if err := unixsock.EnsurePrivateDir(r.socketDir()); err != nil {
		return "", err
	}
	v := &view{terminal: t, profile: profile, socket: r.viewSocket(t), launch: launch, shows: conversation}
	listener, err := unixsock.ListenAtomically(v.socket)
	if err != nil {
		return "", fmt.Errorf("open the OpenCode view socket of terminal %s: %w", t, err)
	}
	v.server = &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) { r.report(v, w, req) })}
	if err := r.host.Records().SaveTerminalView(harness.TerminalView{Terminal: t, Kind: linkKind, Profile: profile}); err != nil {
		_ = listener.Close()
		_ = os.Remove(v.socket)
		return "", err
	}
	if !r.host.Life().Go("opencodeView", func() { _ = v.server.Serve(listener) }) {
		_ = listener.Close()
		_ = os.Remove(v.socket)
		_ = r.host.Records().DeleteTerminalView(t)
		return "", errStopping
	}
	r.mu.Lock()
	r.views[t] = v
	r.mu.Unlock()
	return v.socket, nil
}

func (r *runtime) closeView(t harness.TerminalID) (profile string, closed bool) {
	r.viewMu.Lock()
	defer r.viewMu.Unlock()
	r.mu.Lock()
	v := r.views[t]
	if v != nil {
		profile = v.profile
		delete(r.views, t)
	}
	r.mu.Unlock()
	if v == nil {
		return "", false
	}
	_ = v.server.Close()
	_ = os.Remove(v.socket)
	_ = os.Remove(r.launchFile(t))
	if err := r.host.Records().DeleteTerminalView(t); err != nil {
		r.host.Logf("opencode: forget the view of terminal %s: %v", t, err)
	}
	return profile, true
}

type route struct {
	Type      string `json:"type"`
	SessionID string `json:"sessionID"`
}

func (r *runtime) report(v *view, w http.ResponseWriter, req *http.Request) {
	if req.Method != http.MethodPost || req.URL.Path != "/route" {
		http.NotFound(w, req)
		return
	}
	var shown route
	if err := json.NewDecoder(io.LimitReader(req.Body, 1<<16)).Decode(&shown); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return
	}
	launch := req.Header.Get(launchHeader)
	if !r.current(v, launch) {
		http.Error(w, errStale.Error(), http.StatusConflict)
		return
	}
	release, ok := r.host.Life().Hold("opencodeViewReport")
	if !ok {
		http.Error(w, errStopping.Error(), http.StatusServiceUnavailable)
		return
	}
	defer release()
	v.reports.Lock()
	err := r.shown(context.Background(), v, launch, shown)
	v.reports.Unlock()
	if err != nil {
		switch {
		case errors.Is(err, errStale):
			http.Error(w, err.Error(), http.StatusConflict)
		case errors.Is(err, errNotFound):
			r.host.Logf("opencode: the view of terminal %s: %v", v.terminal, err)
			http.Error(w, err.Error(), http.StatusNotFound)
		case errors.Is(err, errNestingTooDeep):
			r.host.Logf("opencode: the view of terminal %s: %v", v.terminal, err)
			http.Error(w, err.Error(), http.StatusUnprocessableEntity)
		default:
			r.host.Logf("opencode: the view of terminal %s: %v", v.terminal, err)
			http.Error(w, err.Error(), http.StatusServiceUnavailable)
		}
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (r *runtime) current(v *view, launch string) bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.views[v.terminal] == v && launch != "" && v.launch == launch
}

func (r *runtime) shown(ctx context.Context, v *view, launch string, shown route) error {
	r.mu.Lock()
	if r.views[v.terminal] != v || launch == "" || v.launch != launch {
		r.mu.Unlock()
		return errStale
	}
	if shown.Type != "session" || shown.SessionID == "" {
		v.shows = ""
		r.mu.Unlock()
		return nil
	}
	profile := v.profile
	r.mu.Unlock()
	at, ok := r.server(profile).endpoint()
	if !ok {
		return fmt.Errorf("no server of profile %s answers for conversation %s", profileLabel(profile), shown.SessionID)
	}
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	info, err := at.session(ctx, shown.SessionID)
	for depth := 0; err == nil && info.ParentID != ""; depth++ {
		if depth == maxParents {
			return fmt.Errorf("conversation %s nests deeper than %d: %w", shown.SessionID, maxParents, errNestingTooDeep)
		}
		info, err = at.session(ctx, info.ParentID)
	}
	if err != nil {
		return fmt.Errorf("read conversation %s: %w", shown.SessionID, err)
	}
	r.mu.Lock()
	if r.views[v.terminal] != v || v.launch != launch || v.shows == info.ID {
		r.mu.Unlock()
		return nil
	}
	previous := v.shows
	v.shows = info.ID
	r.mu.Unlock()
	forked := info.Fork != nil && info.Fork.SessionID == previous && previous != ""
	if wait := r.host.Events().Moved(harness.FromTerminal(v.terminal), harness.Move{Conversation: info.ID, ServerConfirmed: true, Forked: forked}); wait != nil {
		return wait(ctx)
	}
	return nil
}
