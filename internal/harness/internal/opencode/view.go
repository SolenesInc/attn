package opencode

import (
	"context"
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
	linkKind = "opencode-server"
	// maxParents is a tripwire: OpenCode nests a subagent one level under the conversation that started it.
	maxParents = 8
)

var errStopping = errors.New("attn is stopping")

type view struct {
	terminal harness.TerminalID
	profile  string
	socket   string
	server   *http.Server
	reports  sync.Mutex
	// shows is the root conversation the view last showed, "" on OpenCode's home screen.
	shows string
}

func (r *runtime) socketDir() string {
	sum := sha256.Sum256([]byte(r.host.DataDir()))
	return filepath.Join("/tmp", "attn-oc-"+hex.EncodeToString(sum[:8]))
}

func (r *runtime) viewSocket(t harness.TerminalID) string {
	sum := sha256.Sum256([]byte(t))
	return filepath.Join(r.socketDir(), "v-"+hex.EncodeToString(sum[:8])+".sock")
}

// openView listens for the reports of the view observer in terminal t, whose launch shows conversation.
func (r *runtime) openView(t harness.TerminalID, profile, conversation string) (string, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if v := r.views[t]; v != nil {
		v.profile = profile
		if conversation != "" {
			v.shows = conversation
		}
		return v.socket, nil
	}
	if err := unixsock.EnsurePrivateDir(r.socketDir()); err != nil {
		return "", err
	}
	v := &view{terminal: t, profile: profile, socket: r.viewSocket(t), shows: conversation}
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
		return "", errStopping
	}
	r.views[t] = v
	return v.socket, nil
}

func (r *runtime) closeView(t harness.TerminalID) (profile string, closed bool) {
	r.mu.Lock()
	v := r.views[t]
	delete(r.views, t)
	r.mu.Unlock()
	if v == nil {
		return "", false
	}
	_ = v.server.Close()
	_ = os.Remove(v.socket)
	if err := r.host.Records().DeleteTerminalView(t); err != nil {
		r.host.Logf("opencode: forget the view of terminal %s: %v", t, err)
	}
	return v.profile, true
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
	release, ok := r.host.Life().Hold("opencodeViewReport")
	if !ok {
		http.Error(w, errStopping.Error(), http.StatusServiceUnavailable)
		return
	}
	defer release()
	v.reports.Lock()
	err := r.shown(context.Background(), v, shown)
	v.reports.Unlock()
	if err != nil {
		r.host.Logf("opencode: the view of terminal %s: %v", v.terminal, err)
	}
	w.WriteHeader(http.StatusNoContent)
}

// shown follows the conversation a view moved to: a child shows its root, home shows none, and another root moves
// the terminal's session to it.
func (r *runtime) shown(ctx context.Context, v *view, shown route) error {
	if shown.Type != "session" || shown.SessionID == "" {
		r.mu.Lock()
		v.shows = ""
		r.mu.Unlock()
		return nil
	}
	at, ok := r.server(v.profile).endpoint()
	if !ok {
		return fmt.Errorf("no server of profile %s answers for conversation %s", v.profile, shown.SessionID)
	}
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	info, err := at.session(ctx, shown.SessionID)
	for depth := 0; err == nil && info.ParentID != ""; depth++ {
		if depth == maxParents {
			return fmt.Errorf("conversation %s nests deeper than %d", shown.SessionID, maxParents)
		}
		info, err = at.session(ctx, info.ParentID)
	}
	if err != nil {
		return fmt.Errorf("read conversation %s: %w", shown.SessionID, err)
	}
	r.mu.Lock()
	if r.views[v.terminal] != v || v.shows == info.ID {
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
