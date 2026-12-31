package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"nhooyr.io/websocket"
)

type app struct {
	conn    *websocket.Conn
	cancel  context.CancelFunc
	profile string
	initial int

	mu        sync.Mutex
	changed   chan struct{}
	events    []event
	output    map[string]*bytes.Buffer
	terminals map[string]string
	closed    error
	requests  int
}

type event struct {
	name string
	data []byte
}

func (w *world) connect() (*app, error) {
	token, err := os.ReadFile(filepath.Join(w.data, config.ClientTokenFile))
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithCancel(context.Background())
	dialing, dialed := context.WithTimeout(ctx, hangGuard)
	defer dialed()
	conn, _, err := websocket.Dial(dialing, "ws://127.0.0.1:"+strconv.Itoa(w.port)+"/ws", nil)
	if err != nil {
		cancel()
		return nil, err
	}
	conn.SetReadLimit(256 << 20)
	a := &app{conn: conn, cancel: cancel, changed: make(chan struct{}), output: map[string]*bytes.Buffer{}, terminals: map[string]string{}}
	go a.read(ctx)
	if err := a.send(protocol.ClientHelloMessage{
		Cmd: protocol.CmdClientHello, ClientKind: protocol.ClientKindNativeApp, Version: "protocol-" + w.protocol,
		Capabilities: []string{protocol.CapabilityBinaryPtyOutput}, ClientToken: protocol.Ptr(strings.TrimSpace(string(token))),
		AppVersion: protocol.Ptr("1.0.0"), AppChannel: protocol.Ptr("source"), AppPid: protocol.Ptr(os.Getpid()),
	}); err != nil {
		a.close()
		return nil, err
	}
	first, err := a.await(protocol.EventInitialState, nil)
	if err != nil {
		a.close()
		return nil, err
	}
	var state struct {
		Selected string `json:"selected_profile_id"`
		Profiles []struct {
			ID string `json:"id"`
		} `json:"profiles"`
	}
	if err := json.Unmarshal(first, &state); err != nil {
		a.close()
		return nil, err
	}
	a.initial, a.profile = len(first), state.Selected
	if a.profile == "" && len(state.Profiles) > 0 {
		a.profile = state.Profiles[0].ID
	}
	return a, nil
}

func (a *app) close() {
	a.cancel()
	_ = a.conn.CloseNow()
}

func (a *app) read(ctx context.Context) {
	for {
		kind, data, err := a.conn.Read(ctx)
		a.mu.Lock()
		switch {
		case err != nil:
			a.closed = err
		case kind == websocket.MessageBinary:
			if terminal, _, output, err := protocol.DecodePtyOutputFrame(data); err == nil {
				a.screen(string(terminal)).Write(output)
			}
		default:
			var head struct {
				Event string `json:"event"`
			}
			_ = json.Unmarshal(data, &head)
			if bytes.Contains(data, []byte(`"runtime_id"`)) {
				var tree any
				_ = json.Unmarshal(data, &tree)
				a.learnTerminals(tree)
			}
			a.events = append(a.events, event{head.Event, data})
		}
		close(a.changed)
		a.changed = make(chan struct{})
		a.mu.Unlock()
		if err != nil {
			return
		}
	}
}

func (a *app) learnTerminals(node any) {
	switch node := node.(type) {
	case map[string]any:
		session, _ := node["session_id"].(string)
		terminal, _ := node["runtime_id"].(string)
		if session != "" && terminal != "" {
			a.terminals[session] = terminal
		}
		for _, child := range node {
			a.learnTerminals(child)
		}
	case []any:
		for _, child := range node {
			a.learnTerminals(child)
		}
	}
}

func (a *app) screen(terminal string) *bytes.Buffer {
	if a.output[terminal] == nil {
		a.output[terminal] = &bytes.Buffer{}
	}
	return a.output[terminal]
}

func (a *app) wait(what string, found func() bool) error {
	guard := time.After(hangGuard)
	for {
		a.mu.Lock()
		done, changed, closed := found(), a.changed, a.closed
		a.mu.Unlock()
		switch {
		case done:
			return nil
		case closed != nil:
			return fmt.Errorf("awaiting %s: %w", what, closed)
		}
		select {
		case <-changed:
		case <-guard:
			return fmt.Errorf("still awaiting %s after %s", what, hangGuard)
		}
	}
}

func (a *app) await(name string, matches func([]byte) bool) ([]byte, error) {
	var found []byte
	err := a.wait(name, func() bool {
		for i, e := range a.events {
			if e.name == name && (matches == nil || matches(e.data)) {
				found = e.data
				a.events = slices.Delete(a.events, i, i+1)
				return true
			}
		}
		return false
	})
	return found, err
}

func (a *app) awaitAny(names ...string) error {
	return a.wait(strings.Join(names, " or "), func() bool {
		return slices.ContainsFunc(a.events, func(e event) bool { return slices.Contains(names, e.name) })
	})
}

func (a *app) forget() {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.events = nil
}

func (a *app) send(message any) error {
	data, err := json.Marshal(message)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.Background(), hangGuard)
	defer cancel()
	return a.conn.Write(ctx, websocket.MessageText, data)
}

func (a *app) requestID() string {
	a.requests++
	return "perf-" + strconv.Itoa(a.requests)
}

type outcome struct {
	Success  bool   `json:"success"`
	Accepted bool   `json:"accepted"`
	Error    string `json:"error"`
}

func (a *app) request(message any, result, idField, id string) (outcome, error) {
	if err := a.send(message); err != nil {
		return outcome{}, err
	}
	data, err := a.await(result, func(data []byte) bool {
		var fields map[string]any
		return json.Unmarshal(data, &fields) == nil && fields[idField] == id
	})
	if err != nil {
		return outcome{}, err
	}
	var out outcome
	err = json.Unmarshal(data, &out)
	return out, err
}

func (a *app) spawn(agent, cwd string) (string, error) {
	id := uuid.NewString()
	out, err := a.request(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: agent, Cwd: cwd,
		ProfileID: protocol.ProfileID(a.profile), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
	}, protocol.EventSpawnResult, "id", id)
	if err == nil && !out.Success {
		err = errors.New(out.Error)
	}
	if err != nil {
		return "", fmt.Errorf("spawn %s: %w", agent, err)
	}
	return id, nil
}

func (a *app) terminal(session string) (string, error) {
	var terminal string
	err := a.wait("a pane for session "+session, func() bool {
		terminal = a.terminals[session]
		return terminal != ""
	})
	return terminal, err
}

func (a *app) attach(terminal string) error {
	out, err := a.request(protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(terminal)},
		protocol.EventAttachResult, "id", terminal)
	if err == nil && !out.Success {
		err = errors.New(out.Error)
	}
	if err != nil {
		return fmt.Errorf("attach %s: %w", terminal, err)
	}
	return nil
}

func (a *app) open(agent, cwd string) (session, terminal string, err error) {
	if session, err = a.spawn(agent, cwd); err != nil {
		return "", "", err
	}
	if terminal, err = a.terminal(session); err != nil {
		return "", "", err
	}
	return session, terminal, a.attach(terminal)
}

func (a *app) closeSession(session string) error {
	request := a.requestID()
	out, err := a.request(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session), RequestID: protocol.Ptr(request)},
		protocol.EventSessionCloseResult, "session_id", session)
	if err == nil && !out.Accepted {
		err = errors.New(out.Error)
	}
	if err != nil {
		return fmt.Errorf("close session %s: %w", session, err)
	}
	return nil
}

// A terminal's last screenful of 100 columns, escapes included.
const shownInAnError = 3000

func (a *app) typed(terminal, keys string) error {
	return a.send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(terminal), Data: keys, Source: protocol.Ptr("user")})
}

func (a *app) screenLength(terminal string) int {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.screen(terminal).Len()
}

func (a *app) awaitOutput(terminal string, from int, text string) error {
	err := a.wait("output "+strconv.Quote(text), func() bool {
		shown := a.screen(terminal).Bytes()
		return len(shown) > from && bytes.Contains(shown[from:], []byte(text))
	})
	if err != nil {
		a.mu.Lock()
		defer a.mu.Unlock()
		shown := a.screen(terminal).Bytes()
		return fmt.Errorf("%w; the terminal shows %q", err, shown[max(0, len(shown)-shownInAnError):])
	}
	return nil
}

func (w *world) ask(message map[string]any) (reply []byte, first, total time.Duration, err error) {
	frame, err := json.Marshal(message)
	if err != nil {
		return nil, 0, 0, err
	}
	began := time.Now()
	conn, err := net.Dial("unix", filepath.Join(w.data, "attn.sock"))
	if err != nil {
		return nil, 0, 0, err
	}
	defer conn.Close()
	if err := conn.SetDeadline(began.Add(hangGuard)); err != nil {
		return nil, 0, 0, err
	}
	if _, err := conn.Write(append(frame, '\n')); err != nil {
		return nil, 0, 0, err
	}
	in := bufio.NewReaderSize(conn, 1<<20)
	if _, err := in.Peek(1); err != nil {
		return nil, 0, 0, fmt.Errorf("%v: %w", message["cmd"], err)
	}
	first = time.Since(began)
	reply, err = in.ReadBytes('\n')
	if err != nil {
		return nil, 0, 0, fmt.Errorf("%v: %w", message["cmd"], err)
	}
	total = time.Since(began)
	var head struct {
		Ok    bool   `json:"ok"`
		Error string `json:"error"`
	}
	if err := json.Unmarshal(reply, &head); err != nil || !head.Ok {
		return nil, 0, 0, fmt.Errorf("%v %v refused: %s %v", message["cmd"], message["command"], head.Error, err)
	}
	return reply, first, total, nil
}

func commandMessage(profile, command string, args map[string]any) map[string]any {
	return map[string]any{"cmd": protocol.CmdRunCommand, "command": command, "args": args, "profile_id": profile}
}

func (w *world) command(profile, command string, args map[string]any, result any) error {
	reply, _, _, err := w.ask(commandMessage(profile, command, args))
	if err != nil || result == nil {
		return err
	}
	var response struct {
		Result json.RawMessage `json:"command_result"`
	}
	if err := json.Unmarshal(reply, &response); err != nil {
		return err
	}
	return json.Unmarshal(response.Result, result)
}
