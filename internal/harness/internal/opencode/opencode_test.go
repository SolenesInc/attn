package opencode

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/server"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/transcript"
)

type testLife struct {
	ctx context.Context
	wg  sync.WaitGroup
}

func (l *testLife) Go(_ string, fn func()) bool {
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

func (l *testLife) Do(_ string, fn func()) bool {
	if l.ctx.Err() != nil {
		return false
	}
	fn()
	return true
}

func (l *testLife) Hold(string) (func(), bool) {
	if l.ctx.Err() != nil {
		return nil, false
	}
	return func() {}, true
}

func (l *testLife) Context() context.Context { return l.ctx }

type recordedTurn struct {
	session harness.SessionID
	event   harness.TurnEvent
}

type recordedCompaction struct {
	session    harness.SessionID
	compaction harness.Compaction
}

type testEvents struct {
	harness.Events
	mu           sync.Mutex
	turns        []recordedTurn
	replied      []harness.SessionID
	compactions  []recordedCompaction
	compacting   []bool
	onCompaction func(harness.SessionID, harness.Compaction)
}

func (e *testEvents) Turn(r harness.Reporter, _ time.Time, ev harness.TurnEvent) {
	e.mu.Lock()
	e.turns = append(e.turns, recordedTurn{session: r.Session(), event: ev})
	e.mu.Unlock()
}

func (e *testEvents) Replied(s harness.SessionID) {
	e.mu.Lock()
	e.replied = append(e.replied, s)
	e.mu.Unlock()
}

func (e *testEvents) Compaction(s harness.SessionID, c harness.Compaction) {
	e.mu.Lock()
	e.compactions = append(e.compactions, recordedCompaction{session: s, compaction: c})
	fn := e.onCompaction
	e.mu.Unlock()
	if fn != nil {
		fn(s, c)
	}
}

func (e *testEvents) Compacting(_ harness.Reporter, active bool, _ string) {
	e.mu.Lock()
	e.compacting = append(e.compacting, active)
	e.mu.Unlock()
}

func (e *testEvents) Usage(harness.SessionID, string, bool, []sessioncost.Observation) {}

func (e *testEvents) Tool(harness.SessionID, harness.ToolUse) error { return nil }

func (e *testEvents) snapshot() ([]recordedTurn, []harness.SessionID, []recordedCompaction) {
	e.mu.Lock()
	defer e.mu.Unlock()
	return slices.Clone(e.turns), slices.Clone(e.replied), slices.Clone(e.compactions)
}

type testSessions struct {
	harness.HostSessions
	mu            sync.Mutex
	list          []*protocol.Session
	holders       map[string]harness.SessionID
	conversations map[harness.SessionID]string
	remote        map[harness.SessionID]bool
	unprompted    map[harness.SessionID]bool
}

func (s *testSessions) Get(id harness.SessionID) *protocol.Session {
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, sess := range s.list {
		if sess.ID == id {
			return sess
		}
	}
	return nil
}

func (s *testSessions) List() []*protocol.Session {
	s.mu.Lock()
	defer s.mu.Unlock()
	return slices.Clone(s.list)
}

func (s *testSessions) Holder(profile, conv string) harness.SessionID {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.holders[profile+":"+conv]
}

func (s *testSessions) Lifetime(harness.SessionID) (harness.ID, harness.Kind, harness.Lifetime) {
	return ID, harness.Terminal, harness.InServer
}

func (s *testSessions) Conversation(id harness.SessionID) string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.conversations[id]
}

func (s *testSessions) Remote(id harness.SessionID) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.remote[id]
}

func (s *testSessions) LaunchInfo(id harness.SessionID, _ harness.ID) harness.SessionLaunchInfo {
	s.mu.Lock()
	defer s.mu.Unlock()
	return harness.SessionLaunchInfo{Unprompted: s.unprompted[id]}
}

type testTerminals struct {
	harness.HostTerminals
	mu        sync.Mutex
	live      map[harness.TerminalID]bool
	removed   []harness.TerminalID
	removedCh chan harness.TerminalID
	started   []harness.TerminalSpec
	onStart   func(harness.TerminalSpec) error
}

func (t *testTerminals) Live(context.Context) map[harness.TerminalID]struct{} {
	t.mu.Lock()
	defer t.mu.Unlock()
	out := make(map[harness.TerminalID]struct{}, len(t.live))
	for id, up := range t.live {
		if up {
			out[id] = struct{}{}
		}
	}
	return out
}

func (t *testTerminals) Info(_ context.Context, id harness.TerminalID) (harness.TerminalInfo, bool, error) {
	t.mu.Lock()
	defer t.mu.Unlock()
	return harness.TerminalInfo{Running: t.live[id]}, true, nil
}

func (t *testTerminals) Remove(_ context.Context, id harness.TerminalID) error {
	t.mu.Lock()
	delete(t.live, id)
	t.removed = append(t.removed, id)
	ch := t.removedCh
	t.mu.Unlock()
	if ch != nil {
		select {
		case ch <- id:
		default:
		}
	}
	return nil
}

func (t *testTerminals) Start(_ context.Context, spec harness.TerminalSpec) error {
	t.mu.Lock()
	t.started = append(t.started, spec)
	t.live[spec.ID] = true
	fn := t.onStart
	t.mu.Unlock()
	if fn != nil {
		return fn(spec)
	}
	return nil
}

func (t *testTerminals) Adopt(context.Context, harness.TerminalID) {}

type testHost struct {
	harness.Host
	dataDir    string
	life       *testLife
	clock      *stepclock.Clock
	events     *testEvents
	sessions   *testSessions
	terminals  *testTerminals
	enabled    bool
	binary     string
	clock      *stepclock.Clock
	mu         sync.Mutex
	mcpServers []harness.MCPServer
	logs       []string
}

func newTestHost(t *testing.T) (*testHost, adapter) {
	t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	life := &testLife{ctx: ctx}
	t.Cleanup(func() {
		cancel()
		life.wg.Wait()
	})
	h := &testHost{
		dataDir: t.TempDir(),
		life:    life,
		clock:   stepclock.New(),
		events:  &testEvents{},
		sessions: &testSessions{
			holders:       map[string]harness.SessionID{},
			conversations: map[harness.SessionID]string{},
			remote:        map[harness.SessionID]bool{},
			unprompted:    map[harness.SessionID]bool{},
		},
		terminals: &testTerminals{
			live:      map[harness.TerminalID]bool{},
			removedCh: make(chan harness.TerminalID, 8),
		},
		enabled: true,
		clock:   stepclock.New(),
	}
	a := New(func(string) harness.Host { return h }).(adapter)
	return h, a
}

func (h *testHost) Life() harness.Life               { return h.life }
func (h *testHost) Clock() harness.Clock             { return h.clock }
func (h *testHost) Events() harness.Events           { return h.events }
func (h *testHost) Sessions() harness.HostSessions   { return h.sessions }
func (h *testHost) Terminals() harness.HostTerminals { return h.terminals }
func (h *testHost) DataDir() string                  { return h.dataDir }
func (h *testHost) LoginEnv() []string               { return nil }
func (h *testHost) PluginMCPServers() []harness.MCPServer {
	h.mu.Lock()
	defer h.mu.Unlock()
	return slices.Clone(h.mcpServers)
}
func (h *testHost) ServerTools(string) (harness.AgentTools, bool) {
	return harness.AgentTools{}, false
}
func (h *testHost) Setting(s *setting.Setting) string {
	if s == setting.OpenCodeTerminalEnabled {
		if h.enabled {
			return "true"
		}
		return "false"
	}
	return ""
}
func (h *testHost) Executable(_ harness.ID, _ harness.Kind, _ harness.Executable, configured string) (string, error) {
	if configured != "" {
		return configured, nil
	}
	return h.binary, nil
}
func (h *testHost) Logf(format string, args ...any) {
	h.mu.Lock()
	h.logs = append(h.logs, fmt.Sprintf(format, args...))
	h.mu.Unlock()
}
func (h *testHost) InvalidateModels(harness.ID, harness.Kind, string) {}

func attachTestServer(t *testing.T, h *testHost, a adapter, profile string, srv *httptest.Server, binary string) *serverEntry {
	t.Helper()
	s := a.r.server(profile)
	h.terminals.mu.Lock()
	h.terminals.live[s.terminal] = true
	h.terminals.mu.Unlock()
	at := endpoint{
		URL:      srv.URL,
		Password: "secret",
		Binary:   binary,
		Config:   server.Digest(a.r.serverEnv(s)...),
	}
	s.set(at)
	s.inst.Connect(nil, server.Spec{Binary: at.Binary, ConfigHash: at.Config})
	return s
}

func TestPageAndLastReplyTerminateOnExactMultipleWithEmptyNextCursor(t *testing.T) {
	h, a := newTestHost(t)
	var pageCalls, lastReplyCalls atomic.Int32

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		q := r.URL.Query()
		kind := q.Get("type")
		cursor := q.Get("cursor")
		w.Header().Set("Content-Type", "application/json")

		if kind == "" {
			pageCalls.Add(1)
			msgs := make([]map[string]any, historyPage)
			for i := range historyPage {
				msgs[i] = map[string]any{
					"id":   fmt.Sprintf("msg_%03d", i),
					"type": "user",
					"text": fmt.Sprintf("u%d", i),
					"time": map[string]int64{"created": int64(i + 1)},
				}
			}
			_ = json.NewEncoder(w).Encode(map[string]any{
				"data":   msgs,
				"cursor": map[string]string{"next": ""},
			})
			return
		}

		if kind == "assistant" {
			lastReplyCalls.Add(1)
			if r.URL.Path == "/api/session/ses_exact_tool_only/message" {
				msgs := make([]map[string]any, historyPage)
				for i := range historyPage {
					msgs[i] = map[string]any{
						"id":      fmt.Sprintf("msg_%03d", i),
						"type":    "assistant",
						"content": []any{map[string]any{"type": "tool", "id": "call1", "name": "shell", "state": map[string]any{"status": "completed"}}},
						"time":    map[string]int64{"created": int64(100 - i), "completed": int64(100 - i)},
					}
				}
				_ = json.NewEncoder(w).Encode(map[string]any{
					"data":   msgs,
					"cursor": map[string]string{"next": ""},
				})
				return
			}
			if cursor == "" {
				msgs := make([]map[string]any, historyPage)
				for i := range historyPage {
					msgs[i] = map[string]any{
						"id":      fmt.Sprintf("msg_p1_%03d", i),
						"type":    "assistant",
						"content": []any{map[string]any{"type": "tool", "id": "call1", "name": "shell", "state": map[string]any{"status": "completed"}}},
						"time":    map[string]int64{"created": int64(200 - i), "completed": int64(200 - i)},
					}
				}
				_ = json.NewEncoder(w).Encode(map[string]any{
					"data":   msgs,
					"cursor": map[string]string{"next": "page2"},
				})
				return
			}
			_ = json.NewEncoder(w).Encode(map[string]any{
				"data": []any{map[string]any{
					"id":      "msg_found",
					"type":    "assistant",
					"content": []any{map[string]any{"type": "text", "text": "found across tool page"}},
					"time":    map[string]int64{"created": 50, "completed": 50},
				}},
				"cursor": map[string]string{"next": ""},
			})
		}
	}))
	defer srv.Close()

	h.sessions.list = []*protocol.Session{{ID: "sess_keep", ProfileID: "prof1", Agent: ID}}
	attachTestServer(t, h, a, "prof1", srv, "opencode")

	page, err := a.Page(context.Background(), harness.ConversationRef{Profile: "prof1", ID: "ses_exact"}, transcript.PageOptions{Forward: true, Limit: historyPage})
	if err != nil {
		t.Fatalf("Page error: %v", err)
	}
	if !page.AtEnd || len(page.Events) != historyPage {
		t.Fatalf("Page = (%d events, atEnd=%v), want %d events at end", len(page.Events), page.AtEnd, historyPage)
	}
	if got := pageCalls.Load(); got != 1 {
		t.Fatalf("Page made %d requests, want 1", got)
	}

	reply, err := a.LastReply(context.Background(), harness.ConversationRef{Profile: "prof1", ID: "ses_exact_tool_only"}, 1000)
	if err != nil {
		t.Fatalf("LastReply error: %v", err)
	}
	if reply != "" {
		t.Fatalf("LastReply = %q, want empty", reply)
	}
	if got := lastReplyCalls.Load(); got != 1 {
		t.Fatalf("LastReply made %d requests on empty next cursor, want 1", got)
	}

	lastReplyCalls.Store(0)
	reply, err = a.LastReply(context.Background(), harness.ConversationRef{Profile: "prof1", ID: "ses_two_pages"}, 1000)
	if err != nil {
		t.Fatalf("LastReply two-page error: %v", err)
	}
	if reply != "found across tool page" || lastReplyCalls.Load() != 2 {
		t.Fatalf("LastReply two-page = (%q, %d calls), want %q in 2 calls", reply, lastReplyCalls.Load(), "found across tool page")
	}
}

func TestOpenCodePageBackwardQueryAndForwardResume(t *testing.T) {
	h, a := newTestHost(t)
	ref := harness.ConversationRef{Profile: "prof1", ID: "ses_paged"}

	var items []map[string]any
	for i := 1; i <= 5; i++ {
		text := fmt.Sprintf("msg %d", i)
		if i == 1 {
			text = "EarlyNeedle msg 1"
		} else if i == 5 {
			text = "LateNeedle msg 5"
		}
		items = append(items, map[string]any{
			"id":      fmt.Sprintf("m%d", i),
			"type":    "assistant",
			"content": []any{map[string]any{"type": "text", "text": text}},
			"time":    map[string]int64{"created": int64(i * 10), "completed": int64(i * 10)},
		})
	}
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		q := r.URL.Query()
		limit, _ := strconv.Atoi(q.Get("limit"))
		if limit <= 0 {
			limit = 2
		}
		order := q.Get("order")
		offset := 0
		if c := q.Get("cursor"); c != "" {
			parts := strings.SplitN(c, ":", 2)
			order = parts[0]
			offset, _ = strconv.Atoi(parts[1])
		}
		ordered := make([]map[string]any, len(items))
		copy(ordered, items)
		if order == "desc" {
			slices.Reverse(ordered)
		}
		end := min(offset+limit, len(ordered))
		next := ""
		if end < len(ordered) {
			next = fmt.Sprintf("%s:%d", order, end)
		}
		_ = json.NewEncoder(w).Encode(map[string]any{
			"data":   ordered[offset:end],
			"cursor": map[string]string{"next": next},
		})
	}))
	defer srv.Close()

	h.sessions.list = []*protocol.Session{{ID: "sess_keep", ProfileID: "prof1", Agent: ID}}
	attachTestServer(t, h, a, "prof1", srv, "opencode")

	p1, err := a.Page(context.Background(), ref, transcript.PageOptions{Limit: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(p1.Events) != 2 || p1.Events[0].Text != "LateNeedle msg 5" || p1.Events[1].Text != "msg 4" || !p1.AtEnd || p1.AtStart || p1.BeforeCursor == "" || p1.NextCursor == "" {
		t.Fatalf("page 1 = %+v", p1)
	}
	p2, err := a.Page(context.Background(), ref, transcript.PageOptions{Cursor: p1.BeforeCursor, Limit: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(p2.Events) != 2 || p2.Events[0].Text != "msg 3" || p2.Events[1].Text != "msg 2" || p2.AtStart || p2.BeforeCursor == "" {
		t.Fatalf("page 2 = %+v", p2)
	}
	p3, err := a.Page(context.Background(), ref, transcript.PageOptions{Cursor: p2.BeforeCursor, Limit: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(p3.Events) != 1 || p3.Events[0].Text != "EarlyNeedle msg 1" || !p3.AtStart || p3.BeforeCursor != "" {
		t.Fatalf("page 3 = %+v", p3)
	}

	found, err := a.Page(context.Background(), ref, transcript.PageOptions{Query: "needle", Limit: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(found.Events) != 2 || found.Events[0].Text != "LateNeedle msg 5" || found.Events[1].Text != "EarlyNeedle msg 1" || !found.AtStart {
		t.Fatalf("query needle = %+v", found)
	}

	items = append(items, map[string]any{
		"id":      "m6",
		"type":    "assistant",
		"content": []any{map[string]any{"type": "text", "text": "after default read"}},
		"time":    map[string]int64{"created": 60, "completed": 60},
	})
	resumed, err := a.Page(context.Background(), ref, transcript.PageOptions{Forward: true, Cursor: p1.NextCursor, Limit: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(resumed.Events) != 1 || resumed.Events[0].Text != "after default read" || !resumed.AtEnd {
		t.Fatalf("forward resume from default NextCursor = %+v", resumed)
	}
}

func TestWindowPaginatesBackwardAcrossToolHeavyTurns(t *testing.T) {
	h, a := newTestHost(t)

	assistantText := func(id, text string, ts int64) map[string]any {
		return map[string]any{
			"id":      id,
			"type":    "assistant",
			"content": []any{map[string]any{"type": "text", "text": text}},
			"time":    map[string]int64{"created": ts, "completed": ts},
		}
	}
	assistantTool := func(id string, ts int64) map[string]any {
		return map[string]any{
			"id":      id,
			"type":    "assistant",
			"content": []any{map[string]any{"type": "tool", "id": "call_" + id, "name": "shell", "state": map[string]any{"status": "completed"}}},
			"time":    map[string]int64{"created": ts, "completed": ts},
		}
	}

	conversations := map[string][]map[string]any{}

	toolHeavy := []map[string]any{assistantText("msg_new", "second reply", 200)}
	for i := range 60 {
		toolHeavy = append(toolHeavy, assistantTool(fmt.Sprintf("msg_tool_%02d", i), int64(199-i)))
	}
	toolHeavy = append(toolHeavy, assistantText("msg_old", "first reply", 10))
	conversations["ses_tool_heavy"] = toolHeavy

	limits := transcript.AnnotatableWindowLimits()
	exactLimit := make([]map[string]any, 0, limits.MaxMessages+10)
	for i := limits.MaxMessages; i >= 1; i-- {
		exactLimit = append(exactLimit, assistantText(fmt.Sprintf("msg_%02d", i), fmt.Sprintf("reply %d", i), int64(100+i)))
	}
	for i := range 10 {
		exactLimit = append(exactLimit, assistantTool(fmt.Sprintf("msg_old_tool_%02d", i), int64(10-i)))
	}
	conversations["ses_exact_limit"] = exactLimit

	overLimit := make([]map[string]any, 0, limits.MaxMessages+1)
	for i := limits.MaxMessages + 1; i >= 1; i-- {
		overLimit = append(overLimit, assistantText(fmt.Sprintf("msg_%02d", i), fmt.Sprintf("reply %d", i), int64(100+i)))
	}
	conversations["ses_over_limit"] = overLimit

	chunk := strings.Repeat("a", 60*1024)
	overBytes := make([]map[string]any, 5)
	for i := range 5 {
		overBytes[i] = assistantText(fmt.Sprintf("msg_big_%d", 5-i), fmt.Sprintf("%d:%s", 5-i, chunk), int64(50-i))
	}
	conversations["ses_over_bytes"] = overBytes

	var sawNonAssistant atomic.Bool
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		q := r.URL.Query()
		if q.Get("type") != "assistant" {
			sawNonAssistant.Store(true)
		}
		parts := strings.Split(strings.TrimPrefix(r.URL.Path, "/api/session/"), "/")
		list := conversations[parts[0]]
		offset, _ := strconv.Atoi(q.Get("cursor"))
		limit, _ := strconv.Atoi(q.Get("limit"))
		if offset > len(list) {
			offset = len(list)
		}
		end := min(offset+limit, len(list))
		next := ""
		if end < len(list) {
			next = strconv.Itoa(end)
		}
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]any{
			"data":   list[offset:end],
			"cursor": map[string]string{"next": next},
		})
	}))
	defer srv.Close()

	h.sessions.list = []*protocol.Session{{ID: "sess_keep", ProfileID: "prof1", Agent: ID}}
	attachTestServer(t, h, a, "prof1", srv, "opencode")

	win, ok := a.Window(context.Background(), harness.ConversationRef{Profile: "prof1", ID: "ses_tool_heavy"})
	if !ok {
		t.Fatal("Window(ses_tool_heavy) returned not ok")
	}
	if sawNonAssistant.Load() {
		t.Fatal("Window queried without type=assistant")
	}
	gotTexts := make([]string, 0, len(win.Messages))
	for _, m := range win.Messages {
		gotTexts = append(gotTexts, m.Content)
	}
	if !slices.Equal(gotTexts, []string{"first reply", "second reply"}) || win.Report.OmittedPrefix || win.Report.Truncated() {
		t.Fatalf("tool-heavy window = (%q, report=%+v), want [first reply, second reply] with no truncation", gotTexts, win.Report)
	}

	win, ok = a.Window(context.Background(), harness.ConversationRef{Profile: "prof1", ID: "ses_exact_limit"})
	if !ok || len(win.Messages) != limits.MaxMessages || win.Report.OmittedPrefix {
		t.Fatalf("exact-limit window = (ok=%v, count=%d, report=%+v), want %d messages without omitted prefix", ok, len(win.Messages), win.Report, limits.MaxMessages)
	}

	win, ok = a.Window(context.Background(), harness.ConversationRef{Profile: "prof1", ID: "ses_over_limit"})
	if !ok || len(win.Messages) != limits.MaxMessages || !win.Report.OmittedPrefix {
		t.Fatalf("over-limit window = (ok=%v, count=%d, report=%+v), want %d messages with OmittedPrefix=true", ok, len(win.Messages), win.Report, limits.MaxMessages)
	}
	if win.Messages[0].Content != "reply 2" || win.Messages[len(win.Messages)-1].Content != fmt.Sprintf("reply %d", limits.MaxMessages+1) {
		t.Fatalf("over-limit kept [%q .. %q], want newest %d replies", win.Messages[0].Content, win.Messages[len(win.Messages)-1].Content, limits.MaxMessages)
	}

	win, ok = a.Window(context.Background(), harness.ConversationRef{Profile: "prof1", ID: "ses_over_bytes"})
	if !ok || len(win.Messages) != 4 || !win.Report.OmittedPrefix {
		t.Fatalf("over-bytes window = (ok=%v, count=%d, report=%+v), want 4 messages with OmittedPrefix=true", ok, len(win.Messages), win.Report)
	}
}

func TestOneShotRunWithSchemaInjectsSchemaAndExtractsStructuredJSON(t *testing.T) {
	h, a := newTestHost(t)
	h.binary = "opencode"

	var responseText string
	var seenPrompts []string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/api/session":
			var in createSession
			_ = json.NewDecoder(r.Body).Decode(&in)
			_ = json.NewEncoder(w).Encode(map[string]any{"data": map[string]any{"id": in.ID, "model": in.Model}})
		case r.Method == http.MethodPatch:
			_ = json.NewEncoder(w).Encode(map[string]any{"data": map[string]any{}})
		case r.Method == http.MethodDelete:
			w.WriteHeader(http.StatusNoContent)
		case r.Method == http.MethodPost && strings.HasSuffix(r.URL.Path, "/generate"):
			var in struct{ Prompt string }
			_ = json.NewDecoder(r.Body).Decode(&in)
			seenPrompts = append(seenPrompts, in.Prompt)
			_ = json.NewEncoder(w).Encode(map[string]any{"data": map[string]any{
				"text":   responseText,
				"cost":   0.01,
				"tokens": map[string]any{"input": 10, "output": 5},
			}})
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	h.sessions.list = []*protocol.Session{{ID: "sess_keep", ProfileID: "prof1", Agent: ID}}
	attachTestServer(t, h, a, "prof1", srv, "opencode")
	schema := json.RawMessage(`{"type":"object","properties":{"alternatives":{"type":"array","items":{"type":"string"}}},"required":["alternatives"]}`)

	for _, tc := range []struct {
		name     string
		reply    string
		wantJSON string
	}{
		{"raw", `{"alternatives":["Crisp.","Short."]}`, `{"alternatives":["Crisp.","Short."]}`},
		{"fenced", "```json\n{\"alternatives\":[\"Fenced.\"]}\n```", `{"alternatives":["Fenced."]}`},
		{"preamble", "Here are [2] options:\n{\"alternatives\":[\"Extracted.\"]}", `{"alternatives":["Extracted."]}`},
	} {
		t.Run(tc.name, func(t *testing.T) {
			responseText = tc.reply
			res, err := a.Run(context.Background(), harness.OneShotRequest{
				Profile: "prof1",
				Model:   "fakeprov/fake-large",
				System:  "Revise the passage.",
				Input:   "Very wordy passage.",
				Schema:  schema,
			})
			if err != nil {
				t.Fatalf("Run error: %v", err)
			}
			if string(res.Structured) != tc.wantJSON {
				t.Fatalf("Structured = %s, want %s", res.Structured, tc.wantJSON)
			}
			lastPrompt := seenPrompts[len(seenPrompts)-1]
			if !strings.Contains(lastPrompt, string(schema)) || !strings.HasSuffix(lastPrompt, "Very wordy passage.") {
				t.Fatalf("prompt did not embed schema before input: %q", lastPrompt)
			}
		})
	}

	responseText = "plain text"
	res, err := a.Run(context.Background(), harness.OneShotRequest{
		Profile: "prof1",
		Model:   "fakeprov/fake-large",
		System:  "Answer briefly.",
		Input:   "hello",
	})
	if err != nil {
		t.Fatalf("Run without schema error: %v", err)
	}
	if len(res.Structured) != 0 || res.Text != "plain text" {
		t.Fatalf("Run without schema = (%q, %s), want plain text with empty structured", res.Text, res.Structured)
	}
}

func TestStaleFollowerGenerationDoesNotClobberRestartedServerTurn(t *testing.T) {
	h, a := newTestHost(t)
	h.sessions.holders["prof1:ses_root"] = "sess_1"

	stream1Opened := make(chan struct{})
	stream1Closed := make(chan struct{})
	var open1Once, close1Once sync.Once
	srv1 := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/api/event" {
			w.Header().Set("Content-Type", "text/event-stream")
			w.(http.Flusher).Flush()
			open1Once.Do(func() { close(stream1Opened) })
			<-r.Context().Done()
			close1Once.Do(func() { close(stream1Closed) })
			return
		}
		http.NotFound(w, r)
	}))
	defer srv1.Close()

	srv2 := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/api/event" {
			w.Header().Set("Content-Type", "text/event-stream")
			w.(http.Flusher).Flush()
			<-r.Context().Done()
			return
		}
		http.NotFound(w, r)
	}))
	defer srv2.Close()

	s := a.r.server("prof1")
	defer s.released()
	at1 := endpoint{URL: srv1.URL, Password: "p1"}
	a.r.connected(s, at1)
	<-stream1Opened
	gen1 := s.inst.Gen()

	staleFollower := &follower{
		r:       a.r,
		s:       s,
		at:      at1,
		gen:     gen1,
		parents: map[string]string{"ses_root": ""},
		turns:   map[string]*turn{"ses_root": {running: true, asks: map[string]string{"per_1": "shell"}, forms: map[string]string{}}},
		queued:  map[string]queuedItem{},
		calls:   map[string]trackedCall{},
	}

	a.r.compacting("ses_root", pendingCompaction{profile: "prof1", session: "sess_1", input: "cmp_gen2"})
	at2 := endpoint{URL: srv2.URL, Password: "p2"}
	a.r.connected(s, at2)

	<-stream1Closed

	staleFollower.serverGone()
	turns, _, compactions := h.events.snapshot()
	if len(turns) != 0 || len(compactions) != 0 {
		t.Fatalf("stale gen 1 serverGone clobbered gen 2: turns=%+v compactions=%+v", turns, compactions)
	}

	currentFollower := &follower{
		r:       a.r,
		s:       s,
		at:      at2,
		gen:     s.inst.Gen(),
		parents: map[string]string{"ses_root": ""},
		turns:   map[string]*turn{"ses_root": {running: true, asks: map[string]string{}, forms: map[string]string{}}},
		queued:  map[string]queuedItem{},
		calls:   map[string]trackedCall{},
	}
	currentFollower.serverGone()
	turns, _, compactions = h.events.snapshot()
	if len(turns) != 2 || turns[0].event.Turn != harness.TurnAborted || turns[1].event.Turn != harness.TurnEnded {
		t.Fatalf("current gen serverGone turns = %+v, want TurnAborted then TurnEnded", turns)
	}
	if len(compactions) != 2 || compactions[0].compaction.Result != harness.CompactionReady || compactions[1].compaction.Result != harness.CompactionFailed {
		t.Fatalf("current gen serverGone compactions = %+v, want CompactionReady then CompactionFailed", compactions)
	}
}

func TestEnsureHeldReplacesStaleServerWithoutSelfBlockingAndIgnoresRemoteSessions(t *testing.T) {
	h, a := newTestHost(t)
	h.binary = "/bin/opencode-v2"

	srv1 := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]any{"data": []any{}})
	}))
	defer srv1.Close()

	srv2 := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		if r.URL.Path == "/api/model" {
			_ = json.NewEncoder(w).Encode(map[string]any{"data": []any{
				map[string]any{"id": "m2", "providerID": "p", "name": "Model V2"},
			}})
			return
		}
		_ = json.NewEncoder(w).Encode(map[string]any{"data": []any{}})
	}))
	defer srv2.Close()

	h.sessions.list = []*protocol.Session{{ID: "remote_sess", ProfileID: "prof1", Agent: ID}}
	h.sessions.remote["remote_sess"] = true
	if a.r.hasSession("prof1") {
		t.Fatal("hasSession counted a remote outpost session")
	}

	s := attachTestServer(t, h, a, "prof1", srv1, "/bin/opencode-v1")
	defer s.released()
	if a.r.usedBesides(s, "") {
		t.Fatal("usedBesides counted a remote outpost session")
	}

	dbPath := filepath.Join(a.r.profileDir("prof1"), "opencode.db")
	if err := os.MkdirAll(filepath.Dir(dbPath), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(dbPath, []byte("existing"), 0o600); err != nil {
		t.Fatal(err)
	}

	replaced := false
	h.terminals.onStart = func(spec harness.TerminalSpec) error {
		replaced = true
		dir := a.r.profileDir("prof1")
		if err := os.WriteFile(filepath.Join(dir, "address.json"), []byte(`{"url":"`+srv2.URL+`"}`), 0o600); err != nil {
			return err
		}
		return nil
	}

	models, err := a.Models(context.Background(), "prof1", false)
	if err != nil {
		t.Fatalf("Models error: %v", err)
	}
	if !replaced {
		t.Fatal("Models self-blocked in usedBesides and failed to replace the stale server")
	}
	if len(models.List) != 1 || models.List[0].ID != "p/m2" {
		t.Fatalf("Models = %+v, want [p/m2] from upgraded server", models.List)
	}
}

func TestFollowerTrailingReplyDoesNotReviveAndSettleHandlesInterruptedAndCutShort(t *testing.T) {
	h, a := newTestHost(t)
	h.sessions.holders["prof1:ses_root"] = "sess_1"
	h.sessions.unprompted["sess_1"] = true

	var messages map[string][]map[string]any
	var sessionGets atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		if r.Method == http.MethodPost && strings.HasSuffix(r.URL.Path, "/reply") {
			w.WriteHeader(http.StatusNoContent)
			return
		}
		if r.Method == http.MethodGet && strings.HasSuffix(r.URL.Path, "/message") {
			kind := r.URL.Query().Get("type")
			_ = json.NewEncoder(w).Encode(map[string]any{"data": messages[kind], "cursor": map[string]string{"next": ""}})
			return
		}
		if r.Method == http.MethodGet && strings.HasPrefix(r.URL.Path, "/api/session/") {
			sessionGets.Add(1)
			http.NotFound(w, r)
			return
		}
		http.NotFound(w, r)
	}))
	defer srv.Close()

	s := attachTestServer(t, h, a, "prof1", srv, "opencode")
	f := &follower{
		r:       a.r,
		s:       s,
		at:      endpoint{URL: srv.URL, Password: "secret"},
		gen:     s.inst.Gen(),
		parents: map[string]string{},
		turns:   map[string]*turn{},
		queued:  map[string]queuedItem{},
		calls:   map[string]trackedCall{},
	}

	f.handle(context.Background(), serverEvent{Type: "session.created", Data: json.RawMessage(`{"sessionID":"ses_root","parentID":""}`)})
	f.handle(context.Background(), serverEvent{Type: "session.created", Data: json.RawMessage(`{"sessionID":"ses_child","parentID":"ses_root"}`)})
	if sessionGets.Load() != 0 {
		t.Fatalf("session.created triggered %d GETs, want 0", sessionGets.Load())
	}
	if len(f.turns) != 0 {
		t.Fatalf("session.created allocated %d turns, want 0", len(f.turns))
	}

	f.handle(context.Background(), serverEvent{Type: "session.execution.started", Data: json.RawMessage(`{"sessionID":"ses_root"}`)})
	f.handle(context.Background(), serverEvent{Type: "permission.asked", Data: json.RawMessage(`{"id":"per_yolo","sessionID":"ses_root","action":"shell","resources":["npm test"]}`)})
	f.handle(context.Background(), serverEvent{Type: "session.execution.succeeded", Data: json.RawMessage(`{"sessionID":"ses_root"}`)})
	turnsBefore, _, _ := h.events.snapshot()

	f.handle(context.Background(), serverEvent{Type: "permission.replied", Data: json.RawMessage(`{"sessionID":"ses_root","requestID":"per_yolo"}`)})
	f.handle(context.Background(), serverEvent{Type: "form.replied", Data: json.RawMessage(`{"sessionID":"ses_root","id":"frm_ghost"}`)})
	turnsAfter, _, _ := h.events.snapshot()
	if len(turnsAfter) != len(turnsBefore) {
		t.Fatalf("trailing permission/form reply emitted turn events: before=%d after=%d (%+v)", len(turnsBefore), len(turnsAfter), turnsAfter[len(turnsBefore):])
	}

	messages = map[string][]map[string]any{
		"idle":      {{"id": "m_idle1", "type": "idle", "outcome": "succeeded", "time": map[string]int64{"created": 300}}},
		"assistant": {{"id": "m_asst1", "type": "assistant", "content": []any{map[string]any{"type": "text", "text": "turn 1 reply"}}, "time": map[string]int64{"created": 200, "completed": 200}}},
		"user":      {{"id": "m_user2", "type": "user", "text": "turn 2 prompt", "time": map[string]int64{"created": 400}}},
	}
	h.events.mu.Lock()
	h.events.turns = nil
	h.events.replied = nil
	h.events.compactions = nil
	h.events.mu.Unlock()

	f.settle(context.Background(), "ses_root", f.turn("ses_root"))
	turns, replied, _ := h.events.snapshot()
	if len(turns) != 2 || turns[0].event.Turn != harness.TurnAborted || !strings.Contains(turns[0].event.Detail, "server stopped") || len(replied) != 0 {
		t.Fatalf("cut-short Turn 2 settled as turns=%+v replied=%+v, want TurnAborted (server stopped) without Replied", turns, replied)
	}

	messages = map[string][]map[string]any{
		"idle": {{"id": "m_idle2", "type": "idle", "outcome": "interrupted", "time": map[string]int64{"created": 500}}},
		"user": {{"id": "m_user2", "type": "user", "text": "turn 2", "time": map[string]int64{"created": 400}}},
	}
	h.events.mu.Lock()
	h.events.turns = nil
	h.events.mu.Unlock()
	f.settle(context.Background(), "ses_root", f.turn("ses_root"))
	turns, _, _ = h.events.snapshot()
	if len(turns) != 2 || turns[0].event.Turn != harness.TurnAborted || strings.Contains(turns[0].event.Detail, "server stopped") {
		t.Fatalf("interrupted settle = %+v, want explicit interrupted detail instead of server crash", turns)
	}

	messages = map[string][]map[string]any{
		"idle":      {{"id": "m_idle3", "type": "idle", "outcome": "succeeded", "time": map[string]int64{"created": 600}}},
		"assistant": {{"id": "m_asst3", "type": "assistant", "content": []any{map[string]any{"type": "text", "text": "done"}}, "time": map[string]int64{"created": 550, "completed": 550}}},
		"user":      {{"id": "m_user3", "type": "user", "text": "turn 3", "time": map[string]int64{"created": 510}}},
	}
	h.events.mu.Lock()
	h.events.turns = nil
	h.events.replied = nil
	h.events.compactions = nil
	h.events.mu.Unlock()
	f.settle(context.Background(), "ses_root", f.turn("ses_root"))
	turns, replied, compactions := h.events.snapshot()
	if len(turns) != 1 || turns[0].event.Turn != harness.TurnEnded || len(replied) != 1 || replied[0] != "sess_1" {
		t.Fatalf("succeeded settle = (turns=%+v, replied=%+v), want TurnEnded + Replied", turns, replied)
	}
	if len(compactions) != 1 || compactions[0].compaction.Result != harness.CompactionReady {
		t.Fatalf("succeeded settle compactions = %+v, want CompactionReady", compactions)
	}

	sessionGets.Store(0)
	a.r.compacting("ses_root", pendingCompaction{profile: "prof1", session: "sess_1", input: "cmp_del"})
	f.handle(context.Background(), serverEvent{Type: "session.deleted", Data: json.RawMessage(`{"sessionID":"ses_root"}`)})
	if sessionGets.Load() != 0 {
		t.Fatalf("session.deleted triggered %d GETs, want 0", sessionGets.Load())
	}
	if _, ok := f.parents["ses_root"]; ok {
		t.Fatal("session.deleted left root in f.parents")
	}
	if _, ok := f.parents["ses_child"]; ok {
		t.Fatal("session.deleted left child in f.parents")
	}
	if _, ok := a.r.compacted("ses_root"); ok {
		t.Fatal("session.deleted left pending compaction in r.compacts")
	}
	if got := profileLabel(machineScope); strings.Contains(got, "\x00") || got != "machine" {
		t.Fatalf("profileLabel(machineScope) = %q, want %q", got, "machine")
	}
}

func TestBootstrapFailsWhenDatabaseNotCreated(t *testing.T) {
	_, a := newTestHost(t)
	script := filepath.Join(t.TempDir(), "fake-opencode")
	body := "#!/bin/sh\nprintf '{\"url\":\"http://127.0.0.1:1\"}\\n'\ncat >/dev/null\nexit 0\n"
	if err := os.WriteFile(script, []byte(body), 0o700); err != nil {
		t.Fatal(err)
	}
	err := a.r.bootstrap(context.Background(), t.TempDir(), script)
	if err == nil || !strings.Contains(err.Error(), "database") {
		t.Fatalf("bootstrap without creating opencode.db = %v, want missing database error", err)
	}
}

func TestReconcileQueriesSubagentFormsBoundsParentsAndSettlesCompactions(t *testing.T) {
	h, a := newTestHost(t)
	h.sessions.list = []*protocol.Session{{ID: "sess_1", ProfileID: "prof1", Agent: ID, State: protocol.SessionStateWorking}}
	h.sessions.holders["prof1:ses_root"] = "sess_1"
	h.sessions.conversations["sess_1"] = "ses_root"

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.URL.Path == "/api/session/active":
			_ = json.NewEncoder(w).Encode(map[string]any{"data": map[string]any{"ses_root": map[string]string{"type": "running"}}})
		case r.URL.Path == "/api/session" && r.URL.Query().Get("parentID") == "ses_root":
			_ = json.NewEncoder(w).Encode(map[string]any{"data": []any{map[string]any{"id": "ses_sub", "parentID": "ses_root"}}})
		case r.URL.Path == "/api/session" && r.URL.Query().Get("parentID") == "ses_sub":
			_ = json.NewEncoder(w).Encode(map[string]any{"data": []any{map[string]any{"id": "ses_root", "parentID": "ses_sub"}}})
		case r.URL.Path == "/api/session/ses_sub/form":
			_ = json.NewEncoder(w).Encode(map[string]any{"data": []any{map[string]any{"id": "frm_sub", "sessionID": "ses_sub", "title": "Pick one"}}})
		case strings.HasSuffix(r.URL.Path, "/permission"), strings.HasSuffix(r.URL.Path, "/form"):
			_ = json.NewEncoder(w).Encode(map[string]any{"data": []any{}})
		case r.URL.Path == "/api/session/ses_other/message":
			_ = json.NewEncoder(w).Encode(map[string]any{"data": []any{}, "cursor": map[string]string{"next": ""}})
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	s := attachTestServer(t, h, a, "prof1", srv, "opencode")
	a.r.compacting("ses_other", pendingCompaction{profile: "prof1", session: "sess_other", input: "cmp_1"})

	f := &follower{
		r:       a.r,
		s:       s,
		at:      endpoint{URL: srv.URL, Password: "secret"},
		gen:     s.inst.Gen(),
		parents: map[string]string{},
		turns:   map[string]*turn{},
		queued: map[string]queuedItem{
			"stale_q": {root: "ses_gone", conversation: "ses_gone", kind: "user", text: "old"},
			"live_q":  {root: "ses_root", conversation: "ses_root", kind: "user", text: "queued"},
		},
		calls: map[string]trackedCall{
			"stale_call": {root: "ses_gone", conversation: "ses_gone", path: "/tmp/old.go"},
			"live_call":  {root: "ses_root", conversation: "ses_root", path: "/tmp/live.go"},
		},
	}

	f.reconcile(context.Background())

	if _, ok := f.calls["stale_call"]; ok {
		t.Fatalf("reconcile kept stale call: %v", f.calls)
	}
	if call, ok := f.calls["live_call"]; !ok || call.path != "/tmp/live.go" {
		t.Fatalf("reconcile dropped in-flight call on running session: %v", f.calls)
	}
	if _, ok := f.queued["stale_q"]; ok {
		t.Fatalf("reconcile kept stale queued prompt: %v", f.queued)
	}
	if item, ok := f.queued["live_q"]; !ok || item.text != "queued" {
		t.Fatalf("reconcile dropped in-flight queued prompt on live session: %v", f.queued)
	}
	turns, _, compactions := h.events.snapshot()
	if len(turns) != 1 || turns[0].event.Turn != harness.TurnQuestion {
		t.Fatalf("reconcile turns = %+v, want TurnQuestion from subagent form", turns)
	}
	if len(compactions) != 1 || compactions[0].session != "sess_other" || compactions[0].compaction.Result != harness.CompactionFailed {
		t.Fatalf("reconcile compactions = %+v, want CompactionFailed for sess_other", compactions)
	}
	if _, ok := a.r.compacted("ses_other"); ok {
		t.Fatal("reconcile left settled compaction in r.compacts")
	}

	custody := a.Conversation(harness.SessionFacts{
		Lifetime:     harness.InServer,
		Profile:      "prof1",
		Session:      "sess_detached",
		Conversation: "ses_root",
	}).Compact(context.Background(), harness.Input{ID: "cmp_busy"})
	if custody.Outcome != harness.Taken {
		t.Fatalf("Compact with holder = %+v, want Taken (CompactionBusy)", custody)
	}
	delete(h.sessions.holders, "prof1:ses_root")
	custody = a.Conversation(harness.SessionFacts{
		Lifetime:     harness.InServer,
		Profile:      "prof1",
		Session:      "sess_detached",
		Conversation: "ses_root",
	}).Compact(context.Background(), harness.Input{ID: "cmp_busy_no_holder"})
	if custody.Outcome != harness.Deferred {
		t.Fatalf("Compact without holder while running = %+v, want Deferred", custody)
	}

	a.r.compacting("ses_root", pendingCompaction{profile: "prof1", session: "sess_1", input: "cmp_no_holder"})
	f.handle(context.Background(), serverEvent{Type: "session.compaction.ended", Data: json.RawMessage(`{"sessionID":"ses_root","reason":"manual"}`)})
	if _, still := a.r.compacted("ses_root"); still {
		t.Fatal("session.compaction.ended leaked r.compacts entry when holder was empty")
	}
}

type testRecords struct {
	harness.ServerRecords
	mu    sync.Mutex
	views map[harness.TerminalID]harness.TerminalView
}

func (r *testRecords) TerminalViews(string) ([]harness.TerminalView, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	out := make([]harness.TerminalView, 0, len(r.views))
	for _, v := range r.views {
		out = append(out, v)
	}
	return out, nil
}

func (r *testRecords) SaveTerminalView(v harness.TerminalView) error {
	r.mu.Lock()
	if r.views == nil {
		r.views = map[harness.TerminalID]harness.TerminalView{}
	}
	r.views[v.Terminal] = v
	r.mu.Unlock()
	return nil
}

func (r *testRecords) DeleteTerminalView(t harness.TerminalID) error {
	r.mu.Lock()
	delete(r.views, t)
	r.mu.Unlock()
	return nil
}

type testHostWithRecords struct {
	*testHost
	records *testRecords
}

func (h *testHostWithRecords) Records() harness.ServerRecords { return h.records }

func TestViewReportReturns503OnTransientFailureAndRacesCleanlyWithOpenView(t *testing.T) {
	base, _ := newTestHost(t)
	h := &testHostWithRecords{testHost: base, records: &testRecords{}}
	a := New(func(string) harness.Host { return h }).(adapter)
	t.Cleanup(a.Stop)

	socket, err := a.r.openView("term_1", "prof1", "ses_1", "launch1")
	if err != nil {
		t.Fatalf("openView error: %v", err)
	}
	if socket == "" {
		t.Fatal("openView returned empty socket")
	}

	a.r.mu.Lock()
	v := a.r.views["term_1"]
	a.r.mu.Unlock()

	rec := httptest.NewRecorder()
	req := httptest.NewRequest(http.MethodPost, "/route", strings.NewReader(`{"type":"session","sessionID":"ses_2"}`))
	req.Header.Set(launchHeader, "launch1")
	a.r.report(v, rec, req)
	if rec.Code != http.StatusServiceUnavailable {
		t.Fatalf("report without live server answered HTTP %d, want %d", rec.Code, http.StatusServiceUnavailable)
	}

	var wg sync.WaitGroup
	wg.Add(2)
	go func() {
		defer wg.Done()
		for range 20 {
			_, _ = a.r.openView("term_1", "prof1", "ses_1", "launch1")
		}
	}()
	go func() {
		defer wg.Done()
		for range 20 {
			w := httptest.NewRecorder()
			r := httptest.NewRequest(http.MethodPost, "/route", strings.NewReader(`{"type":"session","sessionID":"ses_2"}`))
			r.Header.Set(launchHeader, "launch1")
			a.r.report(v, w, r)
		}
	}()
	wg.Wait()
}

func TestServerMissingAbortsHiddenInTurnSessions(t *testing.T) {
	base, _ := newTestHost(t)
	h := &testHostWithRecords{testHost: base, records: &testRecords{}}
	a := New(func(string) harness.Host { return h }).(adapter)

	h.sessions.list = []*protocol.Session{
		{ID: "sess_hidden_working", ProfileID: "prof1", Agent: ID, State: protocol.SessionStateWorking},
		{ID: "sess_hidden_idle", ProfileID: "prof1", Agent: ID, State: protocol.SessionStateIdle},
		{ID: "sess_remote_working", ProfileID: "prof1", Agent: ID, State: protocol.SessionStateWorking},
	}
	h.sessions.remote["sess_remote_working"] = true

	a.r.serverMissing(context.Background(), "prof1")
	turns, _, _ := h.events.snapshot()
	if len(turns) != 2 || turns[0].session != "sess_hidden_working" || turns[0].event.Turn != harness.TurnAborted || turns[1].event.Turn != harness.TurnEnded {
		t.Fatalf("serverMissing turns = %+v, want TurnAborted+TurnEnded for sess_hidden_working only", turns)
	}
}

func TestReconcileDoesNotFailCompactionStartedByCompactionReady(t *testing.T) {
	h, a := newTestHost(t)
	h.sessions.list = []*protocol.Session{{ID: "sess_1", ProfileID: "prof1", Agent: ID, State: protocol.SessionStateWorking}}
	h.sessions.holders["prof1:ses_root"] = "sess_1"
	h.sessions.conversations["sess_1"] = "ses_root"

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.URL.Path == "/api/session/active":
			_ = json.NewEncoder(w).Encode(map[string]any{"data": map[string]any{}})
		case r.URL.Path == "/api/session/ses_root/message" && r.URL.Query().Get("type") == "idle":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"data":   []any{map[string]any{"id": "idle_1", "outcome": "succeeded", "time": map[string]int64{"created": 200}}},
				"cursor": map[string]string{"next": ""},
			})
		case r.URL.Path == "/api/session/ses_root/message" && r.URL.Query().Get("type") == "assistant":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"data":   []any{map[string]any{"id": "msg_1", "content": []any{map[string]any{"type": "text", "text": "done"}}, "time": map[string]int64{"created": 150, "completed": 190}}},
				"cursor": map[string]string{"next": ""},
			})
		case strings.HasSuffix(r.URL.Path, "/message"),
			strings.HasSuffix(r.URL.Path, "/permission"),
			strings.HasSuffix(r.URL.Path, "/form"),
			r.URL.Path == "/api/session":
			_ = json.NewEncoder(w).Encode(map[string]any{"data": []any{}, "cursor": map[string]string{"next": ""}})
		case r.URL.Path == "/api/session/ses_root":
			_ = json.NewEncoder(w).Encode(map[string]any{"data": map[string]any{"id": "ses_root"}})
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	s := attachTestServer(t, h, a, "prof1", srv, "opencode")

	h.events.onCompaction = func(_ harness.SessionID, c harness.Compaction) {
		if c.Result == harness.CompactionReady {
			a.r.compacting("ses_root", pendingCompaction{profile: "prof1", session: "sess_1", input: "cmp_new"})
		}
	}

	f := &follower{
		r:       a.r,
		s:       s,
		at:      endpoint{URL: srv.URL, Password: "secret"},
		gen:     s.inst.Gen(),
		parents: map[string]string{},
		turns:   map[string]*turn{},
		queued:  map[string]queuedItem{},
		calls:   map[string]trackedCall{},
	}
	f.reconcile(context.Background())

	_, _, compactions := h.events.snapshot()
	if len(compactions) != 1 || compactions[0].compaction.Result != harness.CompactionReady {
		t.Fatalf("compactions = %+v, want only CompactionReady (new compaction must not be failed)", compactions)
	}
	if _, stillPending := a.r.compacted("ses_root"); !stillPending {
		t.Fatal("newly started compaction was consumed by reconcileCompacts")
	}
}

func TestCancelledStartupReleasesOrphanedServer(t *testing.T) {
	h, a := newTestHost(t)
	h.binary = "/bin/opencode-fake"

	dbPath := filepath.Join(a.r.profileDir("prof1"), "opencode.db")
	if err := os.MkdirAll(filepath.Dir(dbPath), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(dbPath, []byte("existing"), 0o600); err != nil {
		t.Fatal(err)
	}

	ctx, cancel := context.WithCancel(context.Background())
	h.terminals.onStart = func(harness.TerminalSpec) error {
		cancel()
		return nil
	}

	_, _, err := a.r.ensureHeld(ctx, "prof1", "", "")
	if !errors.Is(err, context.Canceled) {
		t.Fatalf("ensureHeld err = %v, want context.Canceled", err)
	}
	h.life.wg.Wait()
	h.terminals.mu.Lock()
	live := h.terminals.live[serverTerminal("prof1")]
	started := len(h.terminals.started)
	h.terminals.mu.Unlock()
	if started != 1 {
		t.Fatalf("started terminals = %d, want 1", started)
	}
	if live {
		t.Fatalf("cancelled startup left orphaned server %q live", serverTerminal("prof1"))
	}
}

func TestCallerResolvesHeldConversationsLocallyAndStopsAtHeldAncestor(t *testing.T) {
	h, a := newTestHost(t)
	h.sessions.holders["work:root"] = "session"
	var gets atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		if req.URL.Path == "/api/event" {
			return
		}
		gets.Add(1)
		if req.URL.Path != "/api/session/child" {
			t.Errorf("unexpected lookup %s", req.URL.Path)
		}
		fmt.Fprint(w, `{"data":{"id":"child","parentID":"root"}}`)
	}))
	defer srv.Close()
	s := attachTestServer(t, h, a, "work", srv, "opencode")
	defer s.released()

	check := func(conversation string, want harness.SessionID) {
		t.Helper()
		meta := json.RawMessage(`{"ai.opencode/sessionID":"` + conversation + `"}`)
		if got, _, refusal := a.IdentifyCall(toolSubject("work"), meta); refusal != nil || got != want {
			t.Fatalf("MCP caller for %s = %s, %v, want %s", conversation, got, refusal, want)
		}
		caller := harness.ServerCaller{Variable: ConversationEnv, Scope: "work", Conversation: conversation}
		if got, _, _, ok := a.ResolveCaller(string(caller.Terminal())); !ok || got != want {
			t.Fatalf("CLI caller for %s = %s, want %s", conversation, got, want)
		}
	}
	check("root", "session")
	if got := gets.Load(); got != 0 {
		t.Fatalf("held root lookup made %d HTTP requests, want 0", got)
	}
	check("child", "session")
	if got := gets.Load(); got == 0 {
		t.Fatalf("child lookup made 0 HTTP requests, want parent lookup")
	}
	h.sessions.holders["work:root"] = "next"
	check("child", "next")
}

func TestHistoryStartsColdServerAndOnlyModelsWarmsEachGeneration(t *testing.T) {
	h, a := newTestHost(t)
	h.binary = "/bin/opencode"
	s := a.r.server("work")
	defer s.released()
	dir := a.r.profileDir(s.profile)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "opencode.db"), []byte("existing"), 0o600); err != nil {
		t.Fatal(err)
	}
	var polls atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		if req.URL.Path == "/api/model" {
			if polls.Add(1) == 1 {
				if !s.inst.EnsureMu.TryLock() {
					t.Error("model warm-up held the startup lock")
				} else {
					s.inst.EnsureMu.Unlock()
				}
			}
			fmt.Fprint(w, `{"data":[{"id":"model","providerID":"provider"}]}`)
			return
		}
		fmt.Fprint(w, `{"data":[]}`)
	}))
	defer srv.Close()
	h.terminals.onStart = func(harness.TerminalSpec) error {
		return os.WriteFile(filepath.Join(dir, "address.json"), []byte(`{"url":"`+srv.URL+`"}`), 0o600)
	}
	at, release, err := a.history(t.Context(), harness.ConversationRef{Profile: s.profile, ID: "root"})
	if err != nil {
		t.Fatal(err)
	}
	defer release()
	if got := polls.Load(); got != 0 {
		t.Fatalf("cold history requested models %d times", got)
	}
	list := func() {
		t.Helper()
		models, err := a.Models(t.Context(), s.profile, false)
		if err != nil || len(models.List) != 1 {
			t.Fatalf("Models = %+v, %v", models, err)
		}
	}
	for generation := range 2 {
		if generation > 0 {
			a.r.connected(s, at)
		}
		before := polls.Load()
		list()
		if got := polls.Load() - before; got <= 1 {
			t.Fatalf("first Models made %d requests, want warm-up then listing", got)
		}
		before = polls.Load()
		list()
		if got := polls.Load() - before; got != 1 {
			t.Fatalf("second Models made %d requests, want only listing", got)
		}
	}
}

func TestSettingChangedDrainsDriftedServerOnlyOnceQuiet(t *testing.T) {
	h, a := newTestHost(t)
	h.binary = "/bin/opencode"
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		fmt.Fprint(w, `{"data":[]}`)
	}))
	defer srv.Close()

	s := attachTestServer(t, h, a, "prof1", srv, "/bin/opencode")
	release := a.r.acquireHold(s)

	h.mu.Lock()
	h.mcpServers = []harness.MCPServer{{Name: "acme", URL: "https://mcp.acme.example/v1"}}
	h.mu.Unlock()
	a.SettingChanged(harness.PluginConfigChangedKey)

	if !a.r.sup.DriftPending("prof1") {
		t.Fatal("expected config drift to be pending while lease is held")
	}
	h.terminals.mu.Lock()
	stillLive := h.terminals.live[s.terminal]
	h.terminals.mu.Unlock()
	if !stillLive {
		t.Fatal("drifted server stopped while lease was held")
	}

	release()
	select {
	case got := <-h.terminals.removedCh:
		if got != s.terminal {
			t.Fatalf("removed terminal %s, want %s", got, s.terminal)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("drifted server did not drain after lease released")
	}
	a.r.host.Life().Do("wait", func() {})
	s.inst.EnsureMu.Lock()
	connected := s.inst.Connected()
	s.inst.EnsureMu.Unlock()
	if connected {
		t.Fatal("drifted server remained connected after draining")
	}

	s2 := attachTestServer(t, h, a, "prof2", srv, "/bin/opencode")
	h.mu.Lock()
	h.mcpServers = nil
	h.mu.Unlock()
	a.SettingChanged(harness.PluginConfigChangedKey)
	select {
	case got := <-h.terminals.removedCh:
		if got != s2.terminal {
			t.Fatalf("removed idle drifted terminal %s, want %s", got, s2.terminal)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("idle drifted server did not drain on SettingChanged")
	}
}
