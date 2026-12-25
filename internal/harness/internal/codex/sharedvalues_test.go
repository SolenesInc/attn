package codex

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"slices"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/codexshared"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/rustvalues"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/machinename"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

type object = map[string]any

// sharedStep is one thing that happens to the adapter, what it answered, and what it then did, in the order of each lane.
// Mixed names the lanes where several things happen at once, whose lines are sorted. The programs that ran always are.
type sharedStep struct {
	Do    object           `json:"do"`
	Out   any              `json:"out"`
	Then  map[string][]any `json:"then"`
	Mixed []string         `json:"mixed,omitempty"`
}

const alwaysMixed = "ran"

// trustedHash differs with the path of attn. The launches of codex.json compare it for a path of their own.
var trustedHash = regexp.MustCompile("sha256:[0-9a-f]{64}")

type sharedWorld struct {
	t         *testing.T
	root      string
	answering sync.Mutex
	mu        sync.Mutex
	lanes     map[string][]any
	wrote     chan struct{}
	host      *sharedHost
	adapter   codexHarness
	servers   map[string]*http.Server
	conns     map[*websocket.Conn]string
	tuis      map[string]*sharedTUI
	answers   map[string]any
	held      map[string]chan struct{}
	waiting   map[string]chan any
}

type sharedTUI struct {
	conn    *websocket.Conn
	replies chan codexshared.Message
}

func (w *sharedWorld) say(lane string, what any) {
	w.mu.Lock()
	w.lanes[lane] = append(w.lanes[lane], what)
	w.mu.Unlock()
	select {
	case w.wrote <- struct{}{}:
	default:
	}
}

func (w *sharedWorld) said() (all map[string][]any, count int) {
	w.mu.Lock()
	defer w.mu.Unlock()
	for _, lines := range w.lanes {
		count += len(lines)
	}
	return maps.Clone(w.lanes), count
}

// settle waits until the adapter has done want things.
func (w *sharedWorld) settle(want int) {
	hang := time.After(fakeagent.HangGuard)
	for {
		all, count := w.said()
		if count >= want {
			return
		}
		select {
		case <-w.wrote:
		case <-hang:
			w.t.Errorf("the adapter did %d things, not %d: %v", count, want, all)
			return
		}
	}
}

// handled waits until the adapter has handled what the servers told it. It answers a ping once it reads on, and what it does
// about a message is a brief task by then. A held answer keeps such a task from ending.
func (w *sharedWorld) handled() {
	w.mu.Lock()
	conns, held := slices.Collect(maps.Keys(w.conns)), len(w.held) > 0
	w.mu.Unlock()
	if held {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	for _, conn := range conns {
		_ = conn.Ping(ctx)
	}
	w.host.life.brief.wait(ctx)
	if ctx.Err() != nil {
		w.t.Error("the adapter goes on handling what the servers told it")
	}
}

// pause waits until the adapter does nothing for a while. Only a recording needs it, because it has no count to wait for.
func (w *sharedWorld) pause() map[string][]any {
	const quiet = 250 * time.Millisecond
	for {
		select {
		case <-w.wrote:
		case <-time.After(quiet):
			return w.take()
		}
	}
}

func (w *sharedWorld) take() map[string][]any {
	w.mu.Lock()
	defer w.mu.Unlock()
	lanes := w.lanes
	w.lanes = map[string][]any{}
	return lanes
}

func shaped[T any](from any) T {
	var to T
	raw, err := json.Marshal(from)
	if err == nil {
		err = json.Unmarshal(raw, &to)
	}
	if err != nil {
		panic(err)
	}
	return to
}

func said(err error) any {
	if err == nil {
		return nil
	}
	return err.Error()
}

func (w *sharedWorld) serve(lane, socket, version string) {
	_ = os.Remove(socket)
	listener, err := net.Listen("unix", socket)
	if err != nil {
		w.t.Error(err)
		return
	}
	server := &http.Server{Handler: http.HandlerFunc(func(rw http.ResponseWriter, req *http.Request) {
		conn, err := websocket.Accept(rw, req, nil)
		if err != nil {
			return
		}
		conn.SetReadLimit(-1)
		w.converse(lane, conn, version)
	})}
	w.mu.Lock()
	w.servers[lane] = server
	w.mu.Unlock()
	go func() { _ = server.Serve(listener) }()
}

func (w *sharedWorld) converse(lane string, conn *websocket.Conn, version string) {
	defer func() {
		w.mu.Lock()
		delete(w.conns, conn)
		w.mu.Unlock()
		_ = conn.CloseNow()
	}()
	from := lane
	for {
		_, data, err := conn.Read(context.Background())
		if err != nil {
			return
		}
		var m codexshared.Message
		if json.Unmarshal(data, &m) != nil {
			w.t.Errorf("not a message: %s", data)
			return
		}
		var params any
		_ = json.Unmarshal(m.Params, &params)
		if m.Method == "initialize" {
			info := shaped[struct {
				ClientInfo struct{ Name, Version string }
			}](params)
			if version := info.ClientInfo.Version; version != "1" {
				from = "tui " + version
			}
			w.mu.Lock()
			w.conns[conn] = lane
			w.mu.Unlock()
		}
		if len(m.ID) == 0 {
			w.say(from, object{"told": m.Method})
			continue
		}
		answer := w.answer(m, version)
		w.say(from, object{"asked": m.Method, "params": params})
		go answer(conn)
	}
}

// answer is what the server has to say to the message now, whatever later steps let it answer.
func (w *sharedWorld) answer(m codexshared.Message, version string) func(*websocket.Conn) {
	thread := shaped[struct{ ThreadID string }](m.Params).ThreadID
	w.mu.Lock()
	reply, known := w.answers[m.Method+" "+thread]
	if !known {
		reply, known = w.answers[m.Method]
	}
	held := w.held[m.Method]
	w.mu.Unlock()
	if m.Method == "initialize" {
		reply, known = object{"result": object{"userAgent": "codex-tui/" + version + " (test)"}}, true
	}
	if !known {
		reply = object{"result": object{}}
	}
	answer := maps.Clone(reply.(object))
	answer["id"] = m.ID
	raw, _ := json.Marshal(answer)
	return func(conn *websocket.Conn) {
		if held != nil {
			<-held
		}
		_ = conn.Write(context.Background(), websocket.MessageText, raw)
	}
}

func (w *sharedWorld) stopServer(lane string) {
	w.mu.Lock()
	server := w.servers[lane]
	delete(w.servers, lane)
	var conns []*websocket.Conn
	for conn, on := range w.conns {
		if on == lane {
			conns = append(conns, conn)
		}
	}
	w.mu.Unlock()
	if server != nil {
		_ = server.Close()
	}
	for _, conn := range conns {
		_ = conn.CloseNow()
	}
}

type sharedHost struct {
	harness.Host
	w        *sharedWorld
	life     *sharedLife
	clock    *stepclock.Clock
	mu       sync.Mutex
	set      object
	live     map[harness.TerminalID]string
	views    []harness.TerminalView
	offers   []harness.Notification
	snapshot harness.ProfileSnapshot
	apps     map[string]func(string, any) any
	sockets  map[string]func(context.Context, any) protocol.Response
}

// sharedSet is what the daemon has, as a step sets it.
type sharedSet struct {
	Sessions  []sharedSession              `json:"sessions"`
	Tools     map[string]map[string]string `json:"tools"`
	Plugins   []harness.MCPServer          `json:"plugins"`
	Settings  map[string]string            `json:"settings"`
	Startable string                       `json:"startable"`
	Doctor    string                       `json:"doctor"`
	Placed    map[string]object            `json:"placed"`
	Shell     struct {
		Marks string
		Exit  int
	} `json:"shell"`
}

type sharedSession struct {
	ID           string                  `json:"id"`
	Profile      string                  `json:"profile"`
	Terminal     string                  `json:"terminal"`
	Conversation string                  `json:"conversation"`
	Dir          string                  `json:"dir"`
	State        string                  `json:"state"`
	Path         string                  `json:"path"`
	Typed        bool                    `json:"typed"`
	Hidden       bool                    `json:"hidden"`
	Cap          int                     `json:"cap"`
	Route        string                  `json:"route"`
	Crew         bool                    `json:"crew"`
	Dirs         []string                `json:"dirs"`
	Owns         string                  `json:"owns"`
	Evidence     harness.SessionEvidence `json:"evidence"`
}

type sharedLife struct {
	ctx   context.Context
	stop  context.CancelFunc
	wg    sync.WaitGroup
	brief briefTasks
}

// briefTasks are the adapter's tasks that end without a further step.
type briefTasks struct {
	mu      sync.Mutex
	running int
	ended   chan struct{}
}

var briefTaskNames = []string{"codexServerEvents", "codexInstalledVersion", "codexWorkingCheck", "shared CodexRestart"}

func (b *briefTasks) count(by int) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.running == 0 {
		b.ended = make(chan struct{})
	}
	b.running += by
	if b.running == 0 {
		close(b.ended)
	}
}

func (b *briefTasks) wait(ctx context.Context) {
	b.mu.Lock()
	running, ended := b.running, b.ended
	b.mu.Unlock()
	if running == 0 {
		return
	}
	select {
	case <-ended:
	case <-ctx.Done():
	}
}

func (l *sharedLife) Context() context.Context { return l.ctx }

func (l *sharedLife) Go(name string, fn func()) bool {
	if l.ctx.Err() != nil {
		return false
	}
	if !slices.Contains(briefTaskNames, name) {
		l.wg.Go(fn)
		return true
	}
	l.brief.count(1)
	l.wg.Go(func() {
		defer l.brief.count(-1)
		fn()
	})
	return true
}

func (l *sharedLife) Do(_ string, fn func()) bool { fn(); return true }

func (l *sharedLife) Hold(string) (func(), bool) {
	if l.ctx.Err() != nil {
		return nil, false
	}
	l.wg.Add(1)
	return l.wg.Done, true
}

func (h *sharedHost) world() sharedSet {
	h.mu.Lock()
	defer h.mu.Unlock()
	return shaped[sharedSet](h.set)
}

func (h *sharedHost) session(id harness.SessionID) (sharedSession, bool) {
	for _, s := range h.world().Sessions {
		if s.ID == string(id) {
			return s, true
		}
	}
	return sharedSession{}, false
}

func (h *sharedHost) Life() harness.Life { return h.life }

func (h *sharedHost) Clock() harness.Clock { return h.clock }

func (h *sharedHost) Logf(format string, args ...any) {
	h.w.say("log", spent(fmt.Sprintf(format, args...)))
}

// spent hides how long something took and how many files a process may open.
func spent(line string) string {
	words := strings.Split(line, " ")
	for i, word := range words {
		if strings.HasPrefix(word, "elapsed=") {
			words[i] = "elapsed=*"
		}
		if i > 1 && words[i-1] == "of" && words[i-2] == "limit" {
			words[i] = "*"
		}
	}
	return strings.Join(words, " ")
}

type sharedEvents struct {
	harness.Events
	h *sharedHost
}

func (h *sharedHost) Events() harness.Events { return sharedEvents{h: h} }

func (h *sharedHost) Sessions() harness.HostSessions { return sharedSessions{h: h} }

func (h *sharedHost) Terminals() harness.HostTerminals { return sharedTerminals{h: h} }

func (h *sharedHost) Records() harness.ServerRecords { return h }

func (h *sharedHost) Notifications() harness.HostNotifications { return sharedNotifications{h} }

func (h *sharedHost) Profiles() harness.HostProfiles { return sharedProfiles{h} }

func (h *sharedHost) DataDir() string { return filepath.Join(h.w.root, "data") }

func (h *sharedHost) DaemonSocket() string { return filepath.Join(h.w.root, "attn.sock") }

func (h *sharedHost) LoginEnv() []string {
	return []string{"CODEX_HOME=" + filepath.Join(h.w.root, "codex"), "HOME=" + h.w.root}
}

func (h *sharedHost) SpawnRoutingEnv() []string { return nil }

func (h *sharedHost) PluginMCPServers() []harness.MCPServer { return h.world().Plugins }

func (h *sharedHost) Setting(s *setting.Setting) string { return h.world().Settings[s.Key] }

func (h *sharedHost) tools(subject string) (harness.AgentTools, bool) {
	t, ok := h.world().Tools[subject]
	return harness.AgentTools{URL: t["url"], Credential: t["credential"], Name: "attn", Instructions: t["instructions"]}, ok
}

func (h *sharedHost) ServerTools(subject string) (harness.AgentTools, bool) { return h.tools(subject) }

func (h *sharedHost) TerminalTools(t harness.TerminalID) (harness.AgentTools, bool) {
	return h.tools(string(t))
}

func (h *sharedHost) Executable(_ harness.ID, _ harness.Kind, exe harness.Executable, configured string) (string, error) {
	if configured != "" {
		return configured, nil
	}
	if h.world().Startable == "no codex" {
		return "", errors.New("codex is not on your PATH")
	}
	return filepath.Join(h.w.root, "bin", exe.Default), nil
}

func (h *sharedHost) RunBinary(_ context.Context, binary string, args ...string) ([]byte, error) {
	h.w.say("ran", strings.Join(append([]string{binary}, args...), " "))
	version, err := os.ReadFile(resolvedBinary(binary) + ".version")
	if err != nil {
		return nil, errors.New("no such binary")
	}
	switch args[0] {
	case "--version":
		return []byte(string(version) + "\n"), nil
	case "doctor":
		return []byte(h.world().Doctor), nil
	}
	return []byte("updated\n"), nil
}

func (h *sharedHost) RegisterCron(kind string, interval time.Duration, runOnStart bool, _ func(context.Context) error) func() {
	h.w.say("host", fmt.Sprintf("cron %s every %s, on start %t", kind, interval, runOnStart))
	return func() { h.w.say("host", "enqueue "+kind) }
}

func (h *sharedHost) RegisterClientCommand(cmd string, _ bool, fn func(string, any) any) {
	h.apps[cmd] = fn
}

func (h *sharedHost) RegisterSocketCommand(cmd string, fn func(context.Context, any) protocol.Response) {
	h.sockets[cmd] = fn
}

func (h *sharedHost) RegisterCatalogCommand(string, command.Handler) {}

func (h *sharedHost) RegisterProfileSnapshot(s harness.ProfileSnapshot) func(...string) {
	h.snapshot = s
	return func(...string) {}
}

func (h *sharedHost) TerminalViews(kind string) ([]harness.TerminalView, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	return slices.Clone(h.views), nil
}

func (h *sharedHost) SaveTerminalView(v harness.TerminalView) error {
	h.w.say("views", "save "+string(v.Terminal)+" "+v.Kind+" "+v.Profile)
	h.mu.Lock()
	defer h.mu.Unlock()
	h.views = append(h.views, v)
	return nil
}

func (h *sharedHost) DeleteTerminalView(t harness.TerminalID) error {
	h.w.say("views", "delete "+string(t))
	h.mu.Lock()
	defer h.mu.Unlock()
	h.views = slices.DeleteFunc(h.views, func(v harness.TerminalView) bool { return v.Terminal == t })
	return nil
}

func by(r harness.Reporter) string {
	return strings.TrimSpace(string(r.Session()) + " " + string(r.Terminal()))
}

func (e sharedEvents) Turn(r harness.Reporter, _ time.Time, turn harness.TurnEvent) {
	e.h.w.say("events", object{"turn": turn.Turn, "of": by(r), "inferred": turn.Inferred, "status": turn.Status, "detail": turn.Detail})
}

func (e sharedEvents) Named(s harness.SessionID, title string) {
	e.h.w.say("events", object{"named": s, "title": title})
}

func (e sharedEvents) Moved(r harness.Reporter, m harness.Move) func(context.Context) error {
	e.h.w.say("events", object{"moved": by(r), "to": m.Conversation, "path": m.Path, "confirmed": m.ServerConfirmed, "forked": m.Forked})
	return nil
}

func (e sharedEvents) Compaction(s harness.SessionID, c harness.Compaction) {
	e.h.w.say("events", object{"compaction": s, "result": c.Result, "input": c.Input, "reason": c.Reason})
}

type sharedSessions struct {
	harness.HostSessions
	h *sharedHost
}

func (s sharedSessions) wire(of sharedSession) *protocol.Session {
	return &protocol.Session{ID: protocol.SessionID(of.ID), Agent: codexID, ProfileID: of.Profile, Directory: of.Dir, State: protocol.SessionState(of.State)}
}

func (s sharedSessions) Get(id harness.SessionID) *protocol.Session {
	if of, ok := s.h.session(id); ok {
		return s.wire(of)
	}
	return nil
}

func (s sharedSessions) List() []*protocol.Session {
	var all []*protocol.Session
	for _, of := range s.h.world().Sessions {
		all = append(all, s.wire(of))
	}
	return all
}

func (s sharedSessions) Holder(profile, conversation string) harness.SessionID {
	for _, of := range s.h.world().Sessions {
		if of.Profile == profile && of.Conversation == conversation {
			return harness.SessionID(of.ID)
		}
	}
	return ""
}

func (s sharedSessions) ConversationOwner(_ harness.SessionID, conversation string) harness.SessionID {
	for _, of := range s.h.world().Sessions {
		if of.Owns == conversation {
			return harness.SessionID(of.ID)
		}
	}
	return ""
}

func (s sharedSessions) Lifetime(id harness.SessionID) (harness.ID, harness.Kind, harness.Lifetime) {
	of, ok := s.h.session(id)
	if !ok {
		return "", "", ""
	}
	if of.Typed {
		return codexID, harness.Terminal, harness.InTerminal
	}
	return codexID, harness.Terminal, harness.InServer
}

func (s sharedSessions) Conversation(id harness.SessionID) string {
	of, _ := s.h.session(id)
	return of.Conversation
}

func (s sharedSessions) Hidden(id harness.SessionID) bool {
	of, _ := s.h.session(id)
	return of.Hidden
}

func (s sharedSessions) MirrorLabel(id harness.SessionID) {
	s.h.w.say("sessions", "mirror "+string(id))
}

func (s sharedSessions) LaunchInfo(id harness.SessionID, _ harness.ID) harness.SessionLaunchInfo {
	of, _ := s.h.session(id)
	return harness.SessionLaunchInfo{ContextCap: of.Cap, ApprovalRoute: launchcontract.ApprovalRoute(of.Route), CrewBound: of.Crew, AwarenessDirs: of.Dirs}
}

func (s sharedSessions) Instructions(id harness.SessionID, tools bool, launchMap, _ string) (string, int) {
	if id == "" {
		return "", 0
	}
	return strings.TrimSpace(fmt.Sprintf("You are %s, with tools %t.\n%s", id, tools, launchMap)), 1
}

func (s sharedSessions) Reload(id harness.SessionID, cols, rows int) error {
	s.h.w.say("sessions", fmt.Sprintf("reload %s %dx%d", id, cols, rows))
	return nil
}

func (s sharedSessions) LaunchUnconfirmed(id harness.SessionID, reason string) {
	s.h.w.say("sessions", "unconfirmed "+string(id)+": "+reason)
}

func (s sharedSessions) EnsureTranscriptWatcher(id harness.SessionID, path string) {
	s.h.w.say("sessions", "watch "+string(id)+" "+path)
}

func (s sharedSessions) FinishUsage(id harness.SessionID) {
	s.h.w.say("sessions", "finish usage "+string(id))
}

func (s sharedSessions) Showing(t harness.TerminalID) (harness.SessionID, bool) {
	for _, of := range s.h.world().Sessions {
		if of.Terminal == string(t) {
			return harness.SessionID(of.ID), true
		}
	}
	return "", false
}

func (s sharedSessions) Evidence(id harness.SessionID) (harness.SessionEvidence, bool) {
	of, ok := s.h.session(id)
	return of.Evidence, ok
}

func (s sharedSessions) TraceServerStatus(id harness.SessionID, turn harness.Turn, _ time.Time) {
	s.h.w.say("traces", object{"session": id, "turn": turn})
}

type sharedTerminals struct {
	harness.HostTerminals
	h *sharedHost
}

func (t sharedTerminals) Live(context.Context) map[harness.TerminalID]struct{} {
	t.h.mu.Lock()
	defer t.h.mu.Unlock()
	live := map[harness.TerminalID]struct{}{}
	for id := range t.h.live {
		live[id] = struct{}{}
	}
	return live
}

func (t sharedTerminals) LocalLive(ctx context.Context) map[harness.TerminalID]struct{} {
	return t.Live(ctx)
}

func (t sharedTerminals) Owned(harness.TerminalID) bool { return true }

func (t sharedTerminals) Info(_ context.Context, id harness.TerminalID) (harness.TerminalInfo, bool, error) {
	t.h.mu.Lock()
	defer t.h.mu.Unlock()
	executable, live := t.h.live[id]
	if !live {
		return harness.TerminalInfo{}, true, fs.ErrNotExist
	}
	return harness.TerminalInfo{Running: true, Cols: 100, Rows: 40, Executable: executable}, true, nil
}

// RequireStartable answers once the step under way has its answer, so a restart that the step begins cannot end before it.
func (t sharedTerminals) RequireStartable(context.Context) error {
	t.h.w.answering.Lock()
	defer t.h.w.answering.Unlock()
	if refusal := t.h.world().Startable; refusal != "" {
		return errors.New(refusal)
	}
	return nil
}

func (t sharedTerminals) Adopt(_ context.Context, id harness.TerminalID) {
	t.h.w.say("terminals", "adopt "+string(id))
}

func (t sharedTerminals) Start(_ context.Context, spec harness.TerminalSpec) error {
	t.h.w.say("terminals", object{"start": spec.ID, "agent": spec.Agent, "label": spec.Label, "dir": spec.Dir, "executable": spec.Executable, "argv": append(slices.Clone(spec.Argv[:4]), spec.Argv[5:]...), "env": spec.Env})
	version, err := os.ReadFile(spec.Executable + ".version")
	if err != nil {
		return err
	}
	socket := strings.TrimPrefix(spec.Argv[len(spec.Argv)-1], "unix://")
	t.h.w.serve("server", socket, strings.TrimPrefix(string(version), "codex-cli "))
	t.h.mu.Lock()
	defer t.h.mu.Unlock()
	t.h.live[spec.ID] = spec.Executable
	return nil
}

func (t sharedTerminals) gone(id harness.TerminalID) {
	t.h.mu.Lock()
	_, was := t.h.live[id]
	delete(t.h.live, id)
	t.h.mu.Unlock()
	if was && strings.HasPrefix(string(id), codexServerTerminalPrefix) {
		t.h.w.stopServer("server")
	}
}

func (t sharedTerminals) Kill(_ context.Context, id harness.TerminalID, sig syscall.Signal) error {
	t.h.w.say("terminals", fmt.Sprintf("kill %s %d", id, int(sig)))
	t.gone(id)
	return nil
}

func (t sharedTerminals) Remove(_ context.Context, id harness.TerminalID) error {
	t.h.w.say("terminals", "remove "+string(id))
	t.gone(id)
	return nil
}

func (t sharedTerminals) RemoveExited(_ context.Context, id harness.TerminalID, _ harness.Exited) error {
	t.h.w.say("terminals", "remove exited "+string(id))
	return nil
}

type sharedNotifications struct{ h *sharedHost }

func (n sharedNotifications) List() ([]harness.Notification, error) {
	n.h.mu.Lock()
	defer n.h.mu.Unlock()
	return slices.Clone(n.h.offers), nil
}

func (n sharedNotifications) Ensure(offer harness.Notification) error {
	n.h.w.say("notifications", object{"ensure": offer.ID, "kind": offer.Kind, "severity": offer.Severity, "title": offer.Title, "body": offer.Body, "trigger": offer.Trigger, "impact": offer.Impact, "action": offer.Actions[0].Kind, "label": offer.Actions[0].Label, "source": offer.SourceKind + " " + offer.SourceID})
	n.h.mu.Lock()
	defer n.h.mu.Unlock()
	n.h.offers = append(n.h.offers, offer)
	return nil
}

func (n sharedNotifications) Resolve(id string) error {
	n.h.w.say("notifications", object{"resolve": id})
	n.h.mu.Lock()
	defer n.h.mu.Unlock()
	n.h.offers = slices.DeleteFunc(n.h.offers, func(offer harness.Notification) bool { return offer.ID == id })
	return nil
}

type sharedProfiles struct{ h *sharedHost }

func (p sharedProfiles) List() ([]string, error) { return []string{"p", "q"}, nil }

func (p sharedProfiles) Resolve(_ harness.SessionID, requested string) (string, string, error) {
	if requested == "nobody" {
		return "", "", errors.New("no profile is called nobody")
	}
	return "p", "Personal", nil
}

func (h *sharedHost) Machines() ([]machinename.Machine, error) {
	return []machinename.Machine{{ID: "home-id", Name: "home", Home: true}, {ID: "studio-id", Name: "studio"}}, nil
}

func (h *sharedHost) CallMachine(ctx context.Context, placed protocol.Placed) (protocol.Response, error) {
	message := placed.(protocol.CodexMachineMessage)
	if message.Host == "home-id" {
		return h.sockets[protocol.CmdCodexMachine](ctx, &message), nil
	}
	h.w.say("machines", shaped[object](message))
	reply, known := h.world().Placed[string(message.Action)]
	if !known {
		return protocol.Response{}, errors.New("studio is offline")
	}
	return shaped[protocol.Response](reply), nil
}

func (h *sharedHost) RunInShellTile(_ context.Context, host, profile, desktop, label, command string) (bool, error) {
	h.w.say("machines", strings.Join([]string{host, profile, desktop, label, command}, " | "))
	shell := h.world().Shell
	switch {
	case shell.Marks != "":
		return false, harness.NoShellMarksError{Shell: shell.Marks}
	case shell.Exit != 0:
		return true, fmt.Errorf("run: %w", harness.ShellExitError{Code: shell.Exit})
	}
	return true, nil
}

func (w *sharedWorld) install(version, refusal string) {
	bin := filepath.Join(w.root, "bin")
	path := filepath.Join(bin, "codex-"+version)
	socket := filepath.Join(w.root, "try-"+version)
	script := "#!/bin/sh\nwhile [ $# -gt 1 ]; do shift; done\nln -s '" + socket + "' \"${1#unix://}\"\nexec sleep 1000\n"
	if refusal != "" {
		script = "#!/bin/sh\necho '" + refusal + "' >&2\nexit 3\n"
	}
	w.must(os.MkdirAll(bin, 0o755))
	w.must(os.WriteFile(path, []byte(script), 0o755))
	w.must(os.WriteFile(path+".version", []byte("codex-cli "+version), 0o644))
	_ = os.Remove(filepath.Join(bin, "codex"))
	w.must(os.Symlink(path, filepath.Join(bin, "codex")))
	w.serve("try "+version, socket, version)
}

func (w *sharedWorld) must(err error) {
	if err != nil {
		w.t.Error(err)
	}
}

func newSharedWorld(t *testing.T) *sharedWorld {
	root, err := os.MkdirTemp("", "cx")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(root) })
	if root, err = filepath.EvalSymlinks(root); err != nil {
		t.Fatal(err)
	}
	w := &sharedWorld{
		t: t, root: root, lanes: map[string][]any{}, wrote: make(chan struct{}, 1), servers: map[string]*http.Server{}, conns: map[*websocket.Conn]string{},
		tuis: map[string]*sharedTUI{}, answers: map[string]any{}, held: map[string]chan struct{}{}, waiting: map[string]chan any{},
	}
	ctx, stop := context.WithCancel(context.Background())
	w.host = &sharedHost{
		w: w, life: &sharedLife{ctx: ctx, stop: stop}, clock: stepclock.New(), set: object{}, live: map[harness.TerminalID]string{},
		apps: map[string]func(string, any) any{}, sockets: map[string]func(context.Context, any) protocol.Response{},
	}
	w.adapter = newCodexHarness(w.host)
	t.Cleanup(func() {
		stop()
		w.adapter.Stop()
		_ = os.RemoveAll(w.adapter.shared.dir())
		w.mu.Lock()
		lanes := slices.Collect(maps.Keys(w.servers))
		w.mu.Unlock()
		for _, lane := range lanes {
			w.stopServer(lane)
		}
		w.host.life.wg.Wait()
	})
	return w
}

func (w *sharedWorld) open(name, terminal, version string) any {
	conn, err := codexshared.Dial(context.Background(), w.adapter.shared.viewSocket(harness.TerminalID(terminal)))
	if err != nil {
		return "no connection"
	}
	tui := &sharedTUI{conn: conn, replies: make(chan codexshared.Message, 1)}
	w.mu.Lock()
	w.tuis[name] = tui
	w.mu.Unlock()
	go func() {
		for {
			_, data, err := conn.Read(context.Background())
			if err != nil {
				w.say("screen "+name, "closed")
				close(tui.replies)
				return
			}
			var m codexshared.Message
			w.must(json.Unmarshal(data, &m))
			if m.Method == "" {
				tui.replies <- m
				continue
			}
			w.say("screen "+name, object{"method": m.Method, "params": shaped[any](m.Params)})
		}
	}()
	return w.ask(name, "initialize", object{"clientInfo": object{"name": "codex-tui", "version": version}})
}

func (w *sharedWorld) ask(name, method string, params any) any {
	w.mu.Lock()
	tui := w.tuis[name]
	w.mu.Unlock()
	raw, _ := json.Marshal(object{"id": 1, "method": method, "params": params})
	if err := tui.conn.Write(context.Background(), websocket.MessageText, raw); err != nil {
		return "closed"
	}
	reply, ok := <-tui.replies
	if !ok {
		return "closed"
	}
	if len(reply.Error) > 0 {
		return object{"error": shaped[any](reply.Error)}
	}
	return object{"result": shaped[any](reply.Result)}
}

func text(from object, key string) string {
	value, _ := from[key].(string)
	return value
}

var sharedMessages = map[string]func() any{
	protocol.CmdRestartSharedCodex: func() any { return &protocol.RestartSharedCodexMessage{} },
	protocol.CmdInstallCodexUpdate: func() any { return &protocol.InstallCodexUpdateMessage{} },
	protocol.CmdCodexStatus:        func() any { return &protocol.CodexStatusMessage{} },
	protocol.CmdCodexMachines:      func() any { return &protocol.CodexMachinesMessage{} },
	protocol.CmdCodexMachine:       func() any { return &protocol.CodexMachineMessage{} },
}

func sharedMessage(command string, from any) any {
	message := sharedMessages[command]()
	raw, err := json.Marshal(from)
	if err == nil {
		err = json.Unmarshal(raw, message)
	}
	if err != nil {
		panic(err)
	}
	return message
}

func custody(c harness.Custody) any {
	return object{"outcome": c.Outcome, "reason": c.Reason, "took": c.TookAs}
}

func (w *sharedWorld) do(step object) any {
	ctx := context.Background()
	shared, terminal, session := w.adapter.shared, harness.TerminalID(text(step, "terminal")), harness.SessionID(text(step, "session"))
	profile, conversation := text(step, "profile"), text(step, "conversation")
	facts := harness.SessionFacts{Session: session, Harness: codexID, Kind: harness.Terminal, Profile: profile, Lifetime: harness.InServer, Terminal: terminal, Conversation: conversation, Path: text(step, "path")}
	input := harness.Input{ID: text(step, "id"), Text: text(step, "text"), Turn: map[string]harness.TurnUse{"": harness.Queue, "steer": harness.Steer, "interrupt": harness.Interrupt}[text(step, "turn")]}
	switch what := text(step, "do"); what {
	case "set":
		w.host.mu.Lock()
		defer w.host.mu.Unlock()
		maps.Copy(w.host.set, step["values"].(object))
	case "install":
		w.install(text(step, "version"), text(step, "refusal"))
	case "answer":
		w.mu.Lock()
		defer w.mu.Unlock()
		maps.Copy(w.answers, step["answers"].(object))
	case "hold":
		w.mu.Lock()
		defer w.mu.Unlock()
		w.held[text(step, "method")] = make(chan struct{})
	case "release":
		w.mu.Lock()
		defer w.mu.Unlock()
		close(w.held[text(step, "method")])
		delete(w.held, text(step, "method"))
	case "write":
		path := filepath.Join(w.root, text(step, "file"))
		w.must(os.MkdirAll(filepath.Dir(path), 0o755))
		w.must(os.WriteFile(path, []byte(text(step, "text")), 0o644))
	case "start":
		w.must(w.adapter.Start(ctx))
	case "launch":
		cmd, err := w.adapter.Launch(ctx, harness.LaunchRequest{
			Reason: harness.Reason(text(step, "reason")), Session: session, Terminal: terminal, Profile: profile, Dir: text(step, "dir"),
			Conversation: conversation, TrustedFolder: step["trusted"] == true, Executable: text(step, "executable"),
		})
		if err != nil {
			return object{"error": err.Error()}
		}
		return object{"argv": cmd.Argv[3:], "executable": cmd.Executable, "login": cmd.LoginShell, "titles": cmd.TitleSignals}
	case "open":
		name := text(step, "name")
		if name == "" {
			name = string(terminal)
		}
		return w.open(name, string(terminal), text(step, "version"))
	case "ask":
		return w.ask(text(step, "name"), text(step, "method"), step["params"])
	case "hang up":
		w.mu.Lock()
		tui := w.tuis[text(step, "name")]
		w.mu.Unlock()
		_ = tui.conn.CloseNow()
	case "say":
		raw, _ := json.Marshal(object{"method": step["method"], "params": step["params"]})
		w.mu.Lock()
		conns := slices.Collect(maps.Keys(w.conns))
		w.mu.Unlock()
		for _, conn := range conns {
			_ = conn.Write(ctx, websocket.MessageText, raw)
		}
	case "exited":
		w.adapter.Terminal(terminal, harness.Exited{Code: 1})
	case "server exits":
		sharedTerminals{h: w.host}.gone(terminal)
		w.adapter.Terminal(terminal, harness.Exited{Code: 1})
	case "server drops":
		w.mu.Lock()
		var conns []*websocket.Conn
		for conn, lane := range w.conns {
			if lane == "server" {
				conns = append(conns, conn)
			}
		}
		w.mu.Unlock()
		for _, conn := range conns {
			_ = conn.CloseNow()
		}
	case "dropped":
		w.adapter.Terminal(terminal, harness.Dropped{})
	case "handed":
		w.adapter.Terminal(terminal, harness.Handed{Profile: profile})
	case "restarting":
		w.adapter.Terminal(terminal, harness.Restarting{})
	case "deliver":
		return custody(w.adapter.Conversation(facts).Deliver(ctx, input))
	case "compact":
		return custody(w.adapter.Conversation(facts).Compact(ctx, input))
	case "end":
		w.adapter.End(ctx, harness.Ending{Session: session, Profile: profile, Released: text(step, "released")})
	case "rename":
		w.adapter.Rename(session, text(step, "label"))
	case "setting":
		w.adapter.SettingChanged(text(step, "key"))
	case "released":
		w.adapter.Released(profile)
	case "app":
		command := text(step, "command")
		return timeless(w.host.apps[command](profile, sharedMessage(command, step["message"])))
	case "socket":
		command := text(step, "command")
		return timeless(w.host.sockets[command](ctx, sharedMessage(command, step["message"])))
	case "identify":
		raw, _ := json.Marshal(step["meta"])
		session, who, refusal := w.adapter.IdentifyCall(text(step, "subject"), raw)
		return object{"session": session, "who": who, "refusal": refusal}
	case "caller":
		session, view, profile, ours := w.adapter.ResolveCaller(text(step, "caller"))
		return object{"session": session, "view": view, "profile": profile, "ours": ours}
	case "state":
		return timeless(w.host.snapshot.Changed(profile))
	case "check working":
		shared.checkWorking(session)
	case "check for updates":
		return said(shared.runUpdateCheck(ctx))
	case "admit":
		return said(w.adapter.Admit(harness.ConversationRef{Profile: profile, ID: conversation}))
	case "running":
		w.must(os.MkdirAll(shared.dir(), 0o700))
		executable := filepath.Join(w.root, "bin", "codex-"+text(step, "version"))
		w.serve("server", shared.server(profile).socket, text(step, "version"))
		w.host.mu.Lock()
		defer w.host.mu.Unlock()
		w.host.live[codexServerTerminal(profile)] = executable
	case "viewed":
		w.host.mu.Lock()
		defer w.host.mu.Unlock()
		w.host.live[terminal] = executableOfNobody
		w.host.views = append(w.host.views, harness.TerminalView{Terminal: terminal, Kind: codexLinkKind, Profile: profile})
	case "recover":
		w.adapter.Recover(ctx, harness.RecoverProcesses)
		w.adapter.Recover(ctx, harness.RecoverViews)
	case "stop":
		w.host.life.stop()
		w.adapter.Stop()
	default:
		panic("no step is called " + what)
	}
	return nil
}

const executableOfNobody = "/bin/true"

// timeless leaves out when a restart is forced, and that it is once it runs: an answer can come before or after its start.
func timeless(message any) any {
	out := shaped[object](message)
	for _, within := range []object{out, inner(out, "codex_status_result")} {
		state := inner(within, "shared_codex")
		if state["restart"] == "restarting" {
			delete(state, "force_at")
		} else if state["force_at"] != nil {
			state["force_at"] = "*"
		}
	}
	return out
}

func inner(from object, key string) object {
	value, _ := from[key].(object)
	return value
}

func (w *sharedWorld) run(steps []object, recorded []sharedStep) []sharedStep {
	var all []sharedStep
	attn := launchenv.ActiveAttnExecutable()
	hide := strings.NewReplacer(w.root, "{root}", attn, "{attn}", w.adapter.shared.dir(), "{sockets}")
	for i, step := range steps {
		raw, _ := json.Marshal(step)
		real := shaped[object](json.RawMessage(strings.ReplaceAll(string(raw), "{root}", w.root)))
		var out any
		if name := text(real, "await"); name != "" {
			out = <-w.waiting[name]
		} else if name := text(real, "as"); name != "" {
			answered := make(chan any, 1)
			w.waiting[name] = answered
			go func() { answered <- w.do(real) }()
		} else {
			w.answering.Lock()
			out = w.do(real)
			w.answering.Unlock()
		}
		played := sharedStep{Do: step, Out: out}
		if len(recorded) > i {
			want := 0
			for _, lines := range recorded[i].Then {
				want += len(lines)
			}
			w.settle(want)
			w.handled()
			played.Then, played.Mixed = w.take(), recorded[i].Mixed
		} else {
			w.handled()
			played.Then = w.pause()
			if step["do"] == "recover" {
				played.Mixed = []string{"traces"}
			}
		}
		raw, _ = json.Marshal(played)
		raw = trustedHash.ReplaceAll(raw, []byte("sha256:*"))
		played = shaped[sharedStep](json.RawMessage(hide.Replace(string(raw))))
		for _, lane := range append([]string{alwaysMixed}, played.Mixed...) {
			if played.Then[lane] == nil {
				continue
			}
			played.Then[lane] = inOrder(played.Then[lane])
		}
		all = append(all, played)
	}
	return all
}

func inOrder(lines []any) []any {
	sorted := slices.Clone(lines)
	slices.SortFunc(sorted, func(a, b any) int {
		one, _ := json.Marshal(a)
		other, _ := json.Marshal(b)
		return strings.Compare(string(one), string(other))
	})
	return sorted
}

const sharedPlays = 30

// recordShared plays a scenario anew and often, to learn which lanes have no order.
func recordShared(t *testing.T, steps []object) []sharedStep {
	recorded := newSharedWorld(t).run(steps, nil)
	for range sharedPlays {
		for i, again := range newSharedWorld(t).run(steps, recorded) {
			step := &recorded[i]
			for lane, lines := range step.Then {
				if slices.Contains(step.Mixed, lane) || reflect.DeepEqual(lines, again.Then[lane]) {
					continue
				}
				if !reflect.DeepEqual(inOrder(lines), inOrder(again.Then[lane])) {
					t.Errorf("step %d %v: %s\n%v\nand then\n%v", i, step.Do["do"], lane, lines, again.Then[lane])
				}
				step.Mixed = append(step.Mixed, lane)
				slices.Sort(step.Mixed)
				step.Then[lane] = inOrder(lines)
			}
		}
	}
	return recorded
}

func TestTheRustDaemonsSharedCodexActsAsGos(t *testing.T) {
	const name = "codex_shared.json"
	recorded := rustvalues.Read[map[string][]sharedStep](t, name)
	played := map[string][]sharedStep{}
	for scenario, steps := range sharedScenarios {
		if recorded == nil {
			played[scenario] = recordShared(t, steps)
			continue
		}
		played[scenario] = newSharedWorld(t).run(steps, recorded[scenario])
	}
	rustvalues.Matches(t, name, played)
}
