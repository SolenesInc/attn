package streamjson_test

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harness/internal/streamjson"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

func TestMain(m *testing.M) {
	switch filepath.Base(os.Args[0]) {
	case "claude", fakeagent.ClaudeExitObserverName:
		fakeagent.Main()
	}
	os.Exit(m.Run())
}

const (
	session    = harness.SessionID("sdk-parity")
	credential = "sdk-parity-credential"
	toolsURL   = "http://127.0.0.1:<port>/mcp/attn"
	toolsName  = "attn"
)

var claudeChat = func() chatdef.Definition {
	def := chatdef.ClaudeCode
	def.Protocol = chatdef.StreamJSON
	return def
}()

type life struct {
	ctx    context.Context
	cancel context.CancelFunc
	wg     sync.WaitGroup
}

func newLife() *life {
	ctx, cancel := context.WithCancel(context.Background())
	return &life{ctx: ctx, cancel: cancel}
}

func (l *life) Go(_ string, fn func()) bool {
	if l.ctx.Err() != nil {
		return false
	}
	l.wg.Add(1)
	go func() {
		defer l.wg.Done()
		fn()
	}()
	return true
}

func (l *life) Do(_ string, fn func()) bool { fn(); return true }

func (l *life) Hold(string) (func(), bool) { return func() {}, true }

func (l *life) Context() context.Context { return l.ctx }

func (l *life) end() {
	l.cancel()
	l.wg.Wait()
}

type events struct {
	harness.Events
	reports *reports
}

// reports is what the chat told attn its runs spent, as the last report, and what its calls did, in order.
type reports struct {
	mu         sync.Mutex
	spent      []sessioncost.Observation
	tools      []harness.ToolUse
	compacting []string
	told       chan struct{}
}

// compactingAfter is what the chat has told attn of its compactions once it has told it n times.
func (r *reports) compactingAfter(t *testing.T, n int) []string {
	t.Helper()
	for {
		r.mu.Lock()
		if len(r.compacting) >= n {
			defer r.mu.Unlock()
			return slices.Clone(r.compacting)
		}
		if r.told == nil {
			r.told = make(chan struct{})
		}
		told := r.told
		r.mu.Unlock()
		select {
		case <-told:
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("the chat told attn of its compactions %d times within %s, want %d", len(r.compacting), fakeagent.HangGuard, n)
		}
	}
}

func (events) Compaction(harness.SessionID, harness.Compaction) {}

func (e events) Compacting(_ harness.Reporter, active bool, trigger string) {
	e.reports.mu.Lock()
	defer e.reports.mu.Unlock()
	e.reports.compacting = append(e.reports.compacting, fmt.Sprint(active))
	if e.reports.told != nil {
		close(e.reports.told)
		e.reports.told = nil
	}
}

func (r *reports) spentNow() []sessioncost.Observation {
	r.mu.Lock()
	defer r.mu.Unlock()
	return slices.Clone(r.spent)
}

func (r *reports) toolsNow() []harness.ToolUse {
	r.mu.Lock()
	defer r.mu.Unlock()
	return slices.Clone(r.tools)
}

func (e events) Usage(_ harness.SessionID, _ string, _ bool, spent []sessioncost.Observation) {
	e.reports.mu.Lock()
	defer e.reports.mu.Unlock()
	e.reports.spent = slices.Clone(spent)
}

func (e events) Tool(_ harness.SessionID, use harness.ToolUse) error {
	e.reports.mu.Lock()
	defer e.reports.mu.Unlock()
	e.reports.tools = append(e.reports.tools, use)
	return nil
}

func (events) Turn(harness.Reporter, time.Time, harness.TurnEvent)                        {}
func (events) Prompt(harness.Reporter, time.Time, harness.Prompt)                         {}
func (events) Said(harness.SessionID, string)                                             {}
func (events) Replied(harness.SessionID)                                                  {}
func (events) Settled(string, protocol.InboxRingRecord, bool, *protocol.PeerTurn, func()) {}
func (events) Left(harness.SessionID, harness.Choice)                                     {}

type sessions struct {
	harness.HostSessions
	dir          string
	instructions string
}

func (s sessions) Get(id harness.SessionID) *protocol.Session {
	if id != session {
		return nil
	}
	return &protocol.Session{ID: session, Directory: s.dir, Agent: string(claudeChat.ID()), Kind: harness.Chat}
}

func (s sessions) List() []*protocol.Session { return []*protocol.Session{s.Get(session)} }

func (sessions) Remote(harness.SessionID) bool { return false }

func (s sessions) RefuseStart(harness.SessionID) error { return nil }

func (s sessions) Instructions(harness.SessionID, bool, string, string) (string, int) {
	return s.instructions, 0
}

func (s sessions) BotChatShows(harness.SessionID) string             { return "" }
func (s sessions) InstructionsVersion(harness.SessionID, string) int { return 0 }
func (sessions) BotNotes(_ context.Context, _ harness.SessionID, told harness.BotTold) ([]string, harness.BotTold) {
	return nil, told
}

func (sessions) BeginLaunch(harness.SessionID, string, string, string) {}
func (sessions) RestoreRun(harness.SessionID, string)                  {}

type host struct {
	harness.Host
	life     *life
	clock    *stepclock.Clock
	claude   string
	loginEnv []string
	sessions sessions
	logs     *testLog
	reports  *reports
}

type testLog struct {
	mu    sync.Mutex
	lines []string
}

func (l *testLog) add(line string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.lines = append(l.lines, line)
}

func (l *testLog) String() string {
	l.mu.Lock()
	defer l.mu.Unlock()
	return strings.Join(l.lines, "\n")
}

func (h *host) Life() harness.Life              { return h.life }
func (h *host) Logf(format string, args ...any) { h.logs.add(fmt.Sprintf(format, args...)) }
func (h *host) Events() harness.Events          { return events{reports: h.reports} }
func (h *host) LoginEnv() []string              { return h.loginEnv }
func (h *host) SpawnRoutingEnv() []string       { return nil }
func (h *host) Sessions() harness.HostSessions  { return h.sessions }
func (h *host) Clock() harness.Clock            { return h.clock }
func (h *host) Executable(harness.ID, harness.Kind, harness.Executable, string) (string, error) {
	if h.claude == "" {
		return "", errNoClaude
	}
	return h.claude, nil
}

var errNoClaude = errors.New("no claude executable is installed")

func (h *host) ChatTools(harness.SessionID, string) (harness.AgentTools, bool) {
	return harness.AgentTools{URL: toolsURL, Credential: credential, Name: toolsName}, true
}

func (h *host) PluginMCPServers() []harness.MCPServer { return nil }

func (h *host) Setting(s *setting.Setting) string {
	if s == setting.ChatAgentsEnabled {
		return "true"
	}
	return ""
}

func (h *host) ApprovalRules() harness.HostApprovalRules { return noRules{} }

type noRules struct{}

func (noRules) InScope(harness.SessionID) ([]protocol.ApprovalRule, error) { return nil, nil }

func (noRules) Keep(context.Context, harness.SessionID, protocol.ApprovalRuleScope, string, []string) ([]protocol.ApprovalRule, error) {
	return nil, nil
}

// world is one chat on a real chat log and harness host, with the player as its claude: each incarnation is a
// daemon's chat harness over the same log and hosts, as a restart brings up.
type world struct {
	t         *testing.T
	root      string
	work      string
	tap       string
	logPath   string
	hosts     *harnesshost.Hosts
	clock     *stepclock.Clock
	claude    string
	attn      string
	loginEnv  []string
	base      []string
	instructs string
	logs      *testLog
	log       *chatlog.Log
	life      *life
	h         *streamjson.Harness
	gate      *os.File
	noClaude  bool
	reports   *reports
	offsets   map[int64]bool
}

// stand is the claude a world runs: a scenario's CLI script, or the player of its recording, with the files the
// scenario's run had under its root.
type stand struct {
	scenario  string
	recording string
	gated     bool
	files     map[string]string
}

func newWorld(t *testing.T, s stand, instructions string) *world {
	t.Helper()
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	root, err := os.MkdirTemp("/tmp", "streamjson")
	if err != nil {
		t.Fatal(err)
	}
	w := at(t, root, instructions)
	for _, dir := range []string{filepath.Dir(w.claude), filepath.Dir(w.attn), w.work, w.tap, filepath.Join(root, "home")} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.Symlink(self, w.claude); err != nil {
		t.Fatal(err)
	}
	writeFiles(t, root, s.files)
	stream := fakeagent.ClaudeStream{Scenario: s.scenario, Recording: s.recording, Out: w.tap}
	if s.gated {
		stream.Gate = filepath.Join(root, "gate")
		if err := syscall.Mkfifo(stream.Gate, 0o600); err != nil {
			t.Fatal(err)
		}
		if w.gate, err = os.OpenFile(stream.Gate, os.O_RDWR, 0); err != nil {
			t.Fatal(err)
		}
	}
	if err := fakeagent.WriteClaudeStream(filepath.Dir(w.claude), stream); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(w.attn, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	w.open()
	t.Cleanup(func() {
		w.close()
		for _, r := range harnesshost.ReapDataDir(w.dataRoot()) {
			if r.Outcome != procreap.ReapTerminated && r.Outcome != procreap.ReapAlreadyGone {
				t.Errorf("harness host %s (pid %d) %s: %v", r.ID, r.PID, r.Outcome, r.Err)
			}
		}
		if w.gate != nil {
			w.gate.Close()
		}
		if t.Failed() {
			t.Logf("what the chat harness logged:\n%s", w.logs)
		}
		_ = os.RemoveAll(root)
	})
	return w
}

// writeFiles writes each file under root, by its path from root.
func writeFiles(t *testing.T, root string, files map[string]string) {
	t.Helper()
	for name, content := range files {
		path := filepath.Join(root, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

// at is the world laid out under root, as newWorld made it there.
func at(t *testing.T, root, instructions string) *world {
	w := &world{t: t, root: root, work: filepath.Join(root, "work"), tap: filepath.Join(root, "tap"), logPath: filepath.Join(root, "chatlog.db"), instructs: instructions, logs: &testLog{}, reports: &reports{},
		claude: filepath.Join(root, "bin", "claude"), attn: filepath.Join(root, "attn-bin", "attn")}
	t.Setenv("ATTN_WRAPPER_PATH", w.attn)
	home := filepath.Join(root, "home")
	w.loginEnv = []string{"PATH=/usr/bin:/bin", "HOME=" + home, "USER=sdk-parity"}
	w.base = []string{
		"PATH=" + filepath.Dir(w.attn) + ":/usr/bin:/bin", "HOME=" + home, "USER=sdk-parity",
		"ATTN_INSIDE_APP=1", "ATTN_TERMINAL_ID=" + string(harness.ChatAnchor(session)), "ATTN_AGENT=" + string(claudeChat.ID()),
		"ATTN_WRAPPER_PATH=" + w.attn, "ATTN_AGENT_CREDENTIAL=" + credential,
		"CLAUDE_CODE_ENTRYPOINT=attn", "CLAUDE_CODE_ARTIFACT=0",
	}
	return w
}

func (w *world) dataRoot() string { return filepath.Join(w.root, "data") }

// open reaches the world's chat log and harness hosts, as a starting daemon does.
func (w *world) open() {
	ptyHost := os.Getenv("ATTN_TEST_PTY_HOST")
	if ptyHost == "" {
		w.t.Fatal("ATTN_TEST_PTY_HOST is unset: run this test through scripts/test-go.sh")
	}
	w.hosts = harnesshost.New(harnesshost.Config{DataRoot: w.dataRoot(), DaemonInstanceID: "test", Artifact: ptyhost.Artifact{ID: "test", Path: ptyHost}})
	var err error
	if w.log, err = chatlog.Open(w.logPath); err != nil {
		w.t.Fatal(err)
	}
}

func (w *world) close() {
	if w.life != nil {
		w.life.end()
	}
	w.hosts.Close()
	w.log.Close()
}

// start brings up a chat harness over the world's log and hosts, ending the one before it as a daemon's death would,
// and recovers the chat's agent as a starting daemon does.
func (w *world) start() {
	if w.life != nil {
		w.life.end()
	}
	w.life, w.clock = newLife(), stepclock.New()
	claude := w.claude
	if w.noClaude {
		claude = ""
	}
	h := &host{life: w.life, clock: w.clock, claude: claude, loginEnv: w.loginEnv, sessions: sessions{dir: w.work, instructions: w.instructs}, logs: w.logs, reports: w.reports}
	w.h = streamjson.NewHarness(claudeChat, h, chat.Deps{
		Hosts: func() (*harnesshost.Hosts, error) { return w.hosts, nil },
		Log:   func() (*chatlog.Log, error) { return w.log, nil },
	})
	w.h.Recover(w.life.ctx, harness.RecoverProcesses)
}

func (w *world) entries() []chatlog.Entry {
	w.t.Helper()
	read, err := w.chat().Changed(context.Background(), 0)
	if err != nil {
		w.t.Fatal(err)
	}
	return read.Entries
}

func (w *world) chat() *chatlog.Chat { return w.log.Chat(string(session)) }

func (w *world) head() chatlog.Head {
	w.t.Helper()
	head, err := w.chat().Head(context.Background())
	if err != nil {
		w.t.Fatal(err)
	}
	return head
}

func (w *world) deliver(id, text string, voice harness.Voice) {
	w.t.Helper()
	custody := w.h.Conversation(harness.SessionFacts{Session: session}).Deliver(context.Background(), harness.Input{ID: id, Text: text, Voice: voice})
	if custody.Outcome != harness.Taken {
		w.t.Fatalf("deliver %q: %+v", text, custody)
	}
}

// journalRead is how far the chat has stepped through its agent's journal: the lines the agent wrote and whether
// it has seen the agent exit.
type journalRead struct {
	host    string
	written int
	exited  bool
}

func (w *world) read(head chatlog.Head) journalRead {
	w.t.Helper()
	incarnation, agent, ok := chat.JournalOf(head.Journal.Host)
	if !ok {
		return journalRead{}
	}
	h, err := w.hosts.Find(incarnation)
	if err != nil {
		w.t.Fatal(err)
	}
	lines, err := chat.ReadJournal(harnesshost.JournalPath(h.AgentDir(agent)), 0, 1<<20)
	if errors.Is(err, os.ErrNotExist) && head.Journal.Offset > 0 {
		return journalRead{host: head.Journal.Host, written: math.MaxInt, exited: true}
	}
	if errors.Is(err, os.ErrNotExist) {
		return journalRead{host: head.Journal.Host}
	}
	if err != nil {
		w.t.Fatal(err)
	}
	r := journalRead{host: head.Journal.Host}
	for _, l := range lines {
		if l.End > head.Journal.Offset {
			break
		}
		if w.offsets == nil {
			w.offsets = map[int64]bool{}
		}
		w.offsets[l.End] = true
		switch l.Kind {
		case chat.JournalFromAgent, chat.JournalUnterminated:
			r.written++
		case chat.JournalExited:
			r.exited = true
		}
	}
	return r
}

// until waits on the chat's commits for done on the journal of an agent started after prior, and fails once the
// chat has read that agent's exit and done does not accept it, so a run that went wrong ends the test instead of
// hanging it.
func (w *world) until(what, prior string, done func(journalRead) bool) chatlog.Head {
	w.t.Helper()
	for {
		head := w.head()
		r := w.read(head)
		if r.host != "" && r.host != prior {
			if done(r) {
				return head
			}
			if r.exited {
				w.t.Fatalf("the agent exited before %s", what)
			}
		}
		w.answerCards()
		if _, err := w.chat().Wait(context.Background(), head.Position); err != nil {
			w.t.Fatal(err)
		}
	}
}

// answerCards is the person at the chat: each call the chat holds for them gets Now.
func (w *world) answerCards() {
	w.t.Helper()
	for _, e := range w.entries() {
		c, ok := e.Data.(chatlog.Call)
		if !ok || c.Approval == nil || c.Approval.State != chatlog.ApprovalWaiting {
			continue
		}
		if err := w.h.Approve(context.Background(), session, e.ID, harness.Approval{Choice: harness.ApproveNow}); err != nil {
			w.t.Fatal(err)
		}
	}
}

// chatModeFlags are the flags attn adds, for Accept edits and YOLO, where a recording's Claude took a mode that asks from
// its settings file.
var chatModeFlags = []string{"--permission-mode=acceptEdits", "--permission-mode=bypassPermissions"}

// played is what the player's processes saw and did, as a recording, with each env as its delta against what attn
// itself gives a chat's claude.
func (w *world) played(meta sdkparity.Meta) sdkparity.Recording {
	w.t.Helper()
	spawns, wires, err := sdkparity.ReadProcessLogs(w.tap)
	if err != nil {
		w.t.Fatal(err)
	}
	got := sdkparity.Recording{Meta: meta, Wire: sdkparity.MergeWire(spawns, wires)}
	for _, s := range spawns {
		argv := slices.DeleteFunc(s.Argv[1:], func(arg string) bool { return slices.Contains(chatModeFlags, arg) })
		got.Spawns = append(got.Spawns, sdkparity.Spawn{Argv: argv, Env: sdkparity.EnvDelta(w.base, s.Env), Cwd: s.Cwd})
	}
	return sdkparity.Portable(got, w.root)
}

func kindMatches(await, kind string) bool {
	want := await
	if rest, ok := strings.CutPrefix(await, "message:"); ok {
		want = rest
	}
	return kind == want || strings.HasPrefix(kind, want+"/")
}

func outsOf(rec sdkparity.Recording, proc int) []sdkparity.WireEvent {
	var outs []sdkparity.WireEvent
	for _, e := range rec.Wire {
		if e.Proc == proc && e.Dir == sdkparity.DirOut {
			outs = append(outs, e)
		}
	}
	return outs
}

func hasStdinEnd(rec sdkparity.Recording, proc int) bool {
	return slices.ContainsFunc(rec.Wire, func(e sdkparity.WireEvent) bool { return e.Proc == proc && e.Dir == sdkparity.DirStdinEnd })
}

type userLine struct {
	Message struct {
		Content string `json:"content"`
	} `json:"message"`
	ClientComposed bool `json:"client_composed"`
}

func usersOf(rec sdkparity.Recording, proc int) []userLine {
	var users []userLine
	for _, e := range rec.Wire {
		if e.Proc != proc || e.Dir != sdkparity.DirIn || sdkparity.FrameKind(e.Line) != "user" {
			continue
		}
		var u userLine
		if err := json.Unmarshal(e.Line, &u); err == nil {
			users = append(users, u)
		}
	}
	return users
}

// release lets the gated stand-in write n more lines.
func (w *world) release(n int) {
	w.t.Helper()
	if _, err := w.gate.Write(make([]byte, n)); err != nil {
		w.t.Fatal(err)
	}
}

// written waits until the agent the chat runs has written n lines to its journal, whether or not a chat harness is up
// to read them.
func (w *world) written(n int) {
	w.t.Helper()
	head := w.head()
	incarnation, agent, ok := chat.JournalOf(head.Journal.Host)
	if !ok {
		w.t.Fatal("the chat runs no agent")
	}
	h, err := w.hosts.Find(incarnation)
	if err != nil {
		w.t.Fatal(err)
	}
	watch, err := h.Watch(context.Background(), agent)
	if err != nil {
		w.t.Fatal(err)
	}
	defer func() { watch.Close() }()
	for {
		lines, err := chat.ReadJournal(harnesshost.JournalPath(h.AgentDir(agent)), 0, 1<<20)
		if err != nil {
			w.t.Fatal(err)
		}
		count := 0
		for _, l := range lines {
			if l.Kind == chat.JournalFromAgent {
				count++
			}
		}
		if count >= n {
			return
		}
		select {
		case <-watch.Wake:
		case <-watch.Lost:
			watch.Close()
			if watch, err = h.Watch(context.Background(), agent); err != nil {
				w.t.Fatal(err)
			}
		}
	}
}

// passed waits until the harness host has written the chat's outbox through seq to its agent.
func (w *world) passed(seq int64) {
	w.t.Helper()
	for {
		head := w.head()
		out, err := w.chat().Outbox(context.Background())
		if err != nil {
			w.t.Fatal(err)
		}
		if head.OutSeq >= seq && len(out) == 0 {
			return
		}
		if w.read(head).exited {
			w.t.Fatalf("the agent exited before attn wrote it line %d", seq)
		}
		if _, err := w.chat().Wait(context.Background(), head.Position); err != nil {
			w.t.Fatal(err)
		}
	}
}

func (w *world) stdin() []json.RawMessage {
	w.t.Helper()
	spawns, wires, err := sdkparity.ReadProcessLogs(w.tap)
	if err != nil {
		w.t.Fatal(err)
	}
	var lines []json.RawMessage
	for _, e := range sdkparity.MergeWire(spawns, wires) {
		if e.Dir == sdkparity.DirIn {
			lines = append(lines, e.Line)
		}
	}
	return lines
}
