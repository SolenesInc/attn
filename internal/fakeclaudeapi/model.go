package fakeclaudeapi

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
)

const (
	APIKey              = "sk-ant-api03-attn-stack-test-000000000000"
	ToolPrompt          = "touch the marker file"
	QuestionWaitingPath = "/question-waiting"
	CompactPrompt       = "create a detailed summary of the conversation so far"
	CompactSummary      = "The checkout fix landed and the session closed itself."
	SuggestionPrompt    = "[SUGGESTION MODE"
	GoalUnmetReason     = "the totals are not checked yet"
	RefusedRequest      = "the request was refused"

	goalEvaluatorPrompt = "You are evaluating a stop-condition hook in Claude Code"

	cachedPrefixTokens = 40000
)

type Model struct {
	*httptest.Server
	mu            sync.Mutex
	prompts       []string
	opening       []string
	system        []string
	offered       [][]string
	requestTimes  []time.Time
	compactCount  int
	changed       chan struct{}
	bash          []bashStep
	compact       chan struct{}
	breakCompacts bool
	contextTokens int
	cacheTTL      time.Duration
	suggestion    string
	suggestionAt  chan struct{}
	goalMet       bool
	refuses       string
	recording     bool
	requests      []recordedRequest
	rules         []*scriptedRule
	holds         map[string]*hold
	heldCompacts  func()
}

type recordedRequest struct {
	method, path, answeredBy string
	header                   http.Header
	body                     []byte
}

type bashStep struct {
	after, command string
	background     bool
}

type message struct {
	Role    string          `json:"role"`
	Content json.RawMessage `json:"content"`
}

type tool struct {
	Name string `json:"name"`
}

func New() *Model {
	return &Model{changed: make(chan struct{})}
}

func Start(t testing.TB) *Model {
	t.Helper()
	m := New()
	m.Server = httptest.NewServer(m)
	t.Cleanup(m.Close)
	return m
}

func (m *Model) RunBashAfter(prompt, command string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.bash = append(m.bash, bashStep{after: prompt, command: command})
}

func (m *Model) RunBackgroundBashAfter(prompt, command string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.bash = append(m.bash, bashStep{after: prompt, command: command, background: true})
}

func (m *Model) HoldCompacts() (release func()) {
	m.mu.Lock()
	defer m.mu.Unlock()
	hold := make(chan struct{})
	m.compact = hold
	return sync.OnceFunc(func() {
		close(hold)
		m.mu.Lock()
		defer m.mu.Unlock()
		if m.compact == hold {
			m.compact = nil
		}
	})
}

func (m *Model) HoldSuggestion(text string) (release func()) {
	m.mu.Lock()
	defer m.mu.Unlock()
	hold := make(chan struct{})
	m.suggestion, m.suggestionAt = text, hold
	return sync.OnceFunc(func() { close(hold) })
}

func (m *Model) BreakCompacts(broken bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.breakCompacts = broken
}

func (m *Model) RefuseAfter(prompt string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.refuses = prompt
}

func (m *Model) MeetGoal() {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.goalMet = true
}

func (m *Model) goalVerdict() string {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.goalMet {
		return `{"ok": true, "reason": "the totals are checked"}`
	}
	return `{"ok": false, "reason": "` + GoalUnmetReason + `"}`
}

func (m *Model) SetContextTokens(tokens int) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.contextTokens = tokens
}

// SetCacheTTL sets the prompt cache lifetime reported in cache_creation when SetContextTokens is non-zero
// (5*time.Minute for ephemeral_5m_input_tokens; 0 or time.Hour for ephemeral_1h_input_tokens, the default).
func (m *Model) SetCacheTTL(d time.Duration) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.cacheTTL = d
}

func (m *Model) AwaitPrompt(t testing.TB, contains string) {
	t.Helper()
	m.AwaitPromptSince(t, 0, contains)
}

func (m *Model) Mark() int {
	m.mu.Lock()
	defer m.mu.Unlock()
	return len(m.prompts)
}

func (m *Model) Prompts() []string {
	m.mu.Lock()
	defer m.mu.Unlock()
	return append([]string(nil), m.prompts...)
}

func (m *Model) LastRequestAt() time.Time {
	m.mu.Lock()
	defer m.mu.Unlock()
	if len(m.requestTimes) == 0 {
		return time.Time{}
	}
	return m.requestTimes[len(m.requestTimes)-1]
}

// MessageRequests counts the requests to /v1/messages the model has read. Read it after Close, which waits for the
// requests still being answered.
func (m *Model) MessageRequests() int {
	m.mu.Lock()
	defer m.mu.Unlock()
	return len(m.requestTimes)
}

// RefusingProxyEnv starts a proxy that refuses every request, and returns the variables that send a CLI's traffic
// through it, apart from its traffic to a fake API on this host.
func RefusingProxyEnv(t testing.TB) []string {
	t.Helper()
	proxy := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "egress refused", http.StatusForbidden)
	}))
	t.Cleanup(proxy.Close)
	return []string{
		"HTTPS_PROXY=" + proxy.URL, "HTTP_PROXY=" + proxy.URL, "https_proxy=" + proxy.URL, "http_proxy=" + proxy.URL,
		"NO_PROXY=127.0.0.1,localhost", "no_proxy=127.0.0.1,localhost",
	}
}

func (m *Model) CompactCount() int {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.compactCount
}

func (m *Model) AwaitPromptSince(t testing.TB, mark int, contains string) (opening string) {
	t.Helper()
	i := m.awaitPromptIndex(t, mark, contains)
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.opening[i]
}

func (m *Model) AwaitToolsOffered(t testing.TB, contains string) []string {
	t.Helper()
	return m.AwaitToolsOfferedSince(t, 0, contains)
}

func (m *Model) AwaitToolsOfferedSince(t testing.TB, mark int, contains string) []string {
	t.Helper()
	i := m.awaitPromptIndex(t, mark, contains)
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.offered[i]
}

// AwaitSystemPrompt returns the system prompt of the first request whose prompt contains contains.
func (m *Model) AwaitSystemPrompt(t testing.TB, contains string) string {
	t.Helper()
	i := m.awaitPromptIndex(t, 0, contains)
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.system[i]
}

func (m *Model) awaitPromptIndex(t testing.TB, mark int, contains string) int {
	t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		m.mu.Lock()
		seen, changed := append([]string(nil), m.prompts...), m.changed
		m.mu.Unlock()
		for i := mark; i < len(seen); i++ {
			if strings.Contains(seen[i], contains) {
				return i
			}
		}
		select {
		case <-changed:
		case <-guard.C:
			t.Fatalf("the model saw no prompt with %q within %s; prompts: %q", contains, fakeagent.HangGuard, seen[min(mark, len(seen)):])
		}
	}
}

func (m *Model) record(prompt, opening, system string, offered []string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.prompts = append(m.prompts, prompt)
	m.opening = append(m.opening, opening)
	m.system = append(m.system, system)
	m.offered = append(m.offered, offered)
	close(m.changed)
	m.changed = make(chan struct{})
}

// RecordRequests keeps every request from now on, in memory only, for Requests to summarize.
func (m *Model) RecordRequests() {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.recording = true
}

// Requests returns a sdkparity.SummarizeRequest summary of each recorded request, with rewrite
// applied to each body first so run-specific paths and ids compare alike. It runs after the run, when
// every id the CLI made up is known.
func (m *Model) Requests(rewrite func([]byte) []byte) []json.RawMessage {
	m.mu.Lock()
	requests := slices.Clone(m.requests)
	m.mu.Unlock()
	summaries := make([]json.RawMessage, 0, len(requests))
	for _, req := range requests {
		body := req.body
		if rewrite != nil {
			body = rewrite(body)
		}
		var summary map[string]json.RawMessage
		_ = json.Unmarshal(sdkparity.SummarizeRequest(body, req.header), &summary)
		summary["method"], _ = json.Marshal(req.method)
		summary["path"], _ = json.Marshal(req.path)
		summary["answered_by"], _ = json.Marshal(req.answeredBy)
		encoded, _ := json.Marshal(summary)
		summaries = append(summaries, encoded)
	}
	return summaries
}

func (m *Model) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path == ControlPath {
		m.control(w, r)
		return
	}
	m.mu.Lock()
	recording := m.recording
	m.mu.Unlock()
	if !recording {
		m.serve(w, r)
		return
	}
	body, _ := io.ReadAll(r.Body)
	r.Body = io.NopCloser(bytes.NewReader(body))
	answeredBy := m.serve(w, r)
	m.mu.Lock()
	m.requests = append(m.requests, recordedRequest{method: r.Method, path: r.URL.Path, header: r.Header.Clone(), body: body, answeredBy: answeredBy})
	m.mu.Unlock()
}

func (m *Model) serve(w http.ResponseWriter, r *http.Request) (answeredBy string) {
	switch {
	case r.URL.Path == QuestionWaitingPath:
		m.record(QuestionWaitingPath, "", "", nil)
		return "question_waiting"
	case r.Method == http.MethodPost && strings.HasSuffix(r.URL.Path, "/v1/messages/count_tokens"):
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"input_tokens":1200}`))
		return "count_tokens"
	case r.Method == http.MethodPost && strings.HasSuffix(r.URL.Path, "/v1/messages"):
		return m.answer(w, r)
	default:
		http.NotFound(w, r)
		return "not_found"
	}
}

func messageID() string {
	return newID("msg_")
}

func newID(prefix string) string {
	return prefix + strings.ReplaceAll(uuid.NewString(), "-", "")[:24]
}

func (m *Model) usage() map[string]any {
	m.mu.Lock()
	tokens, ttl := m.contextTokens, m.cacheTTL
	m.mu.Unlock()
	if tokens == 0 {
		return map[string]any{"input_tokens": 1200, "output_tokens": 2, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}
	}
	return contextUsage(tokens, ttl)
}

func (m *Model) contextUsageFor(tokens int) map[string]any {
	m.mu.Lock()
	ttl := m.cacheTTL
	m.mu.Unlock()
	return contextUsage(tokens, ttl)
}

func contextUsage(tokens int, ttl time.Duration) map[string]any {
	read := min(cachedPrefixTokens, tokens)
	written := tokens - read
	creation := map[string]int{"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": written}
	if ttl == 5*time.Minute {
		creation = map[string]int{"ephemeral_5m_input_tokens": written, "ephemeral_1h_input_tokens": 0}
	}
	return map[string]any{
		"input_tokens": 2, "output_tokens": 2,
		"cache_creation_input_tokens": written,
		"cache_read_input_tokens":     read,
		"cache_creation":              creation,
	}
}

func (m *Model) answer(w http.ResponseWriter, r *http.Request) (answeredBy string) {
	var body struct {
		Model    string          `json:"model"`
		Stream   bool            `json:"stream"`
		System   json.RawMessage `json:"system"`
		Tools    []tool          `json:"tools"`
		Messages []message       `json:"messages"`
	}
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return "bad_request"
	}
	m.mu.Lock()
	m.requestTimes = append(m.requestTimes, time.Now())
	m.mu.Unlock()
	callsTool, compacts, suggests := false, false, false
	bash := slices.Contains(body.Tools, tool{Name: "Bash"})
	var step bashStep
	evaluatesGoal := strings.Contains(ContentText(body.System), goalEvaluatorPrompt)
	sideQuery := len(body.Tools) == 0 || evaluatesGoal
	if prompt, asked := textSinceLastReply(body.Messages); asked && !sideQuery {
		if rule := m.match(prompt); rule != nil {
			m.record(prompt, ContentText(body.Messages[0].Content), ContentText(body.System), toolNames(body.Tools))
			m.reply(w, r, rule, body.Model, body.Stream)
			return "rule:" + strconv.Itoa(rule.index)
		}
		callsTool = strings.Contains(prompt, ToolPrompt)
		compacts = strings.Contains(prompt, CompactPrompt)
		suggests = strings.Contains(prompt, SuggestionPrompt)
		m.mu.Lock()
		if bash && len(m.bash) > 0 && strings.Contains(prompt, m.bash[0].after) {
			step, m.bash = m.bash[0], m.bash[1:]
		}
		m.mu.Unlock()
		m.record(prompt, ContentText(body.Messages[0].Content), ContentText(body.System), toolNames(body.Tools))
		m.mu.Lock()
		refused := m.refuses != "" && strings.Contains(prompt, m.refuses)
		m.mu.Unlock()
		if refused {
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusBadRequest)
			_ = json.NewEncoder(w).Encode(map[string]any{"type": "error", "error": map[string]string{"type": "invalid_request_error", "message": RefusedRequest}})
			return "refused"
		}
	}
	usage := m.usage()
	say := "Noted."
	if evaluatesGoal {
		say = m.goalVerdict()
	}
	m.mu.Lock()
	suggestion, suggestionAt := m.suggestion, m.suggestionAt
	m.mu.Unlock()
	if suggests && suggestionAt != nil {
		<-suggestionAt
		say = suggestion
	}
	if compacts {
		m.mu.Lock()
		hold, broken := m.compact, m.breakCompacts
		m.compactCount++
		if !broken {
			m.contextTokens = 0
		}
		m.mu.Unlock()
		if hold != nil {
			<-hold
		}
		if !broken {
			say = "<analysis>The user asked for the checkout fix.</analysis>\n<summary>" + CompactSummary + "</summary>"
		}
	}
	answeredBy = "text"
	switch {
	case evaluatesGoal:
		answeredBy = "goal"
	case suggests:
		answeredBy = "suggestion"
	case compacts:
		answeredBy = "compact"
	case sideQuery:
		answeredBy = "side"
	}
	if step.command != "" && body.Stream {
		writeBashToolUse(w, body.Model, step, usage)
		return "bash"
	}
	if !body.Stream {
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]any{
			"id": messageID(), "type": "message", "role": "assistant", "model": body.Model,
			"content":     []map[string]string{{"type": "text", "text": say}},
			"stop_reason": "end_turn", "stop_sequence": nil, "usage": usage,
		})
		return answeredBy
	}
	w.Header().Set("Content-Type", "text/event-stream")
	w.Header().Set("Cache-Control", "no-cache")
	send := func(event string, payload map[string]any) {
		payload["type"] = event
		encoded, _ := json.Marshal(payload)
		_, _ = fmt.Fprintf(w, "event: %s\ndata: %s\n\n", event, encoded)
	}
	send("message_start", map[string]any{"message": map[string]any{
		"id": messageID(), "type": "message", "role": "assistant", "model": body.Model, "content": []any{},
		"stop_reason": nil, "stop_sequence": nil, "usage": usage,
	}})
	if callsTool {
		send("content_block_start", map[string]any{"index": 0, "content_block": map[string]any{"type": "tool_use", "id": "toolu_mock", "name": "Bash", "input": map[string]any{}}})
		send("content_block_delta", map[string]any{"index": 0, "delta": map[string]string{"type": "input_json_delta", "partial_json": `{"command":"touch marker","description":"Touching a file"}`}})
		send("content_block_stop", map[string]any{"index": 0})
		send("message_delta", map[string]any{"delta": map[string]any{"stop_reason": "tool_use", "stop_sequence": nil}, "usage": map[string]int{"output_tokens": 2}})
		send("message_stop", map[string]any{})
		return "tool"
	}
	send("content_block_start", map[string]any{"index": 0, "content_block": map[string]string{"type": "text", "text": ""}})
	send("content_block_delta", map[string]any{"index": 0, "delta": map[string]string{"type": "text_delta", "text": say}})
	send("content_block_stop", map[string]any{"index": 0})
	send("message_delta", map[string]any{"delta": map[string]any{"stop_reason": "end_turn", "stop_sequence": nil}, "usage": map[string]int{"output_tokens": 2}})
	send("message_stop", map[string]any{})
	return answeredBy
}

func toolNames(tools []tool) []string {
	names := make([]string, 0, len(tools))
	for _, t := range tools {
		names = append(names, t.Name)
	}
	return names
}

func writeBashToolUse(w http.ResponseWriter, model string, step bashStep, usage map[string]any) {
	w.Header().Set("Content-Type", "text/event-stream")
	w.Header().Set("Cache-Control", "no-cache")
	send := func(event string, payload map[string]any) {
		payload["type"] = event
		encoded, _ := json.Marshal(payload)
		_, _ = fmt.Fprintf(w, "event: %s\ndata: %s\n\n", event, encoded)
	}
	input, _ := json.Marshal(map[string]any{"command": step.command, "description": "Run attn", "run_in_background": step.background})
	send("message_start", map[string]any{"message": map[string]any{
		"id": messageID(), "type": "message", "role": "assistant", "model": model, "content": []any{},
		"stop_reason": nil, "stop_sequence": nil, "usage": usage,
	}})
	send("content_block_start", map[string]any{"index": 0, "content_block": map[string]any{"type": "tool_use", "id": "toolu_" + uuid.NewString()[:8], "name": "Bash", "input": map[string]any{}}})
	send("content_block_delta", map[string]any{"index": 0, "delta": map[string]string{"type": "input_json_delta", "partial_json": string(input)}})
	send("content_block_stop", map[string]any{"index": 0})
	send("message_delta", map[string]any{"delta": map[string]any{"stop_reason": "tool_use", "stop_sequence": nil}, "usage": map[string]int{"output_tokens": 20}})
	send("message_stop", map[string]any{})
}

func textSinceLastReply(messages []message) (string, bool) {
	start := 0
	for i, m := range messages {
		if m.Role == "assistant" {
			start = i + 1
		}
	}
	parts := make([]string, 0, len(messages)-start)
	for _, m := range messages[start:] {
		parts = append(parts, ContentText(m.Content))
	}
	return strings.Join(parts, "\n"), len(parts) > 0
}

func ContentText(content json.RawMessage) string {
	var text string
	if json.Unmarshal(content, &text) == nil {
		return text
	}
	var blocks []struct {
		Type    string          `json:"type"`
		Text    string          `json:"text"`
		Content json.RawMessage `json:"content"`
	}
	_ = json.Unmarshal(content, &blocks)
	parts := make([]string, 0, len(blocks))
	for _, block := range blocks {
		switch block.Type {
		case "text":
			parts = append(parts, block.Text)
		case "tool_result":
			parts = append(parts, ContentText(block.Content))
		}
	}
	return strings.Join(parts, "\n")
}
