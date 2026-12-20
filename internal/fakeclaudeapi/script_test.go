package fakeclaudeapi_test

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"regexp"
	"strings"
	"sync"
	"testing"
	"testing/synctest"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/sdkparity"
)

type streamRecorder struct {
	mu         sync.Mutex
	header     http.Header
	status     int
	pending    bytes.Buffer
	body       bytes.Buffer
	deliveries int
}

func (s *streamRecorder) Header() http.Header { return s.header }

func (s *streamRecorder) WriteHeader(status int) { s.status = status }

func (s *streamRecorder) Write(p []byte) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.pending.Write(p)
}

func (s *streamRecorder) Flush() {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.pending.Len() == 0 {
		return
	}
	s.deliveries++
	_, _ = s.pending.WriteTo(&s.body)
}

func serve(m *fakeclaudeapi.Model, s *streamRecorder, r *http.Request) {
	m.ServeHTTP(s, r)
	s.Flush()
}

var eventLine = regexp.MustCompile(`(?m)^event: (\w+)$`)

func (s *streamRecorder) events() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	var events []string
	for _, m := range eventLine.FindAllStringSubmatch(s.body.String(), -1) {
		events = append(events, m[1])
	}
	return events
}

func request(prompt string, stream bool, tools ...string) *http.Request {
	body := map[string]any{"model": "claude-test", "stream": stream, "messages": []map[string]any{{"role": "user", "content": prompt}}}
	var offered []map[string]string
	for _, t := range tools {
		offered = append(offered, map[string]string{"name": t})
	}
	body["tools"] = offered
	encoded, _ := json.Marshal(body)
	return httptest.NewRequest(http.MethodPost, "/v1/messages", bytes.NewReader(encoded))
}

func script(t *testing.T, rules string) *fakeclaudeapi.Model {
	t.Helper()
	parsed, err := fakeclaudeapi.ParseScript([]byte(rules))
	if err != nil {
		t.Fatal(err)
	}
	m := fakeclaudeapi.New()
	m.Script(parsed)
	return m
}

func TestAHeldReplyStopsAfterItsNamedEventUntilAReleaseStep(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		m := script(t, `[{"when": {"prompt": "think, then answer"}, "reply": {"thinking": "weighing", "text": "Answered after the release.",
			"hold": {"name": "after-thinking", "after": "content_block_stop:0"}}}]`)
		reply := &streamRecorder{header: http.Header{}}
		done := make(chan struct{})
		go func() {
			defer close(done)
			serve(m, reply, request("please think, then answer", true, "Bash"))
		}()
		synctest.Wait()
		held := []string{"message_start", "content_block_start", "content_block_delta", "content_block_delta", "content_block_stop"}
		if got := reply.events(); strings.Join(got, " ") != strings.Join(held, " ") {
			t.Fatalf("the held stream sent %v, want %v and nothing after the hold", got, held)
		}

		release := httptest.NewRecorder()
		m.ServeHTTP(release, httptest.NewRequest(http.MethodPost, fakeclaudeapi.ControlPath, strings.NewReader(`{"release": "after-thinking"}`)))
		if release.Code != http.StatusOK {
			t.Fatalf("POST %s release: %d %s", fakeclaudeapi.ControlPath, release.Code, release.Body)
		}
		<-done
		rest := []string{"content_block_start", "content_block_delta", "content_block_stop", "message_delta", "message_stop"}
		if got := reply.events(); strings.Join(got[len(held):], " ") != strings.Join(rest, " ") {
			t.Fatalf("after the release the stream sent %v, want %v", got[len(held):], rest)
		}
		if !strings.Contains(reply.body.String(), "Answered after the release.") || !strings.Contains(reply.body.String(), fakeclaudeapi.ThinkingSignature) {
			t.Fatalf("the reply lacks its text or its thinking signature:\n%s", reply.body.String())
		}

		unknown := httptest.NewRecorder()
		m.ServeHTTP(unknown, httptest.NewRequest(http.MethodPost, fakeclaudeapi.ControlPath, strings.NewReader(`{"release": "nobody"}`)))
		if unknown.Code != http.StatusBadRequest {
			t.Fatalf("releasing a hold no rule declares answered %d, want 400", unknown.Code)
		}
	})
}

func TestAReplyWithoutAHoldReachesTheClientInOneDelivery(t *testing.T) {
	m := script(t, `[{"when": {"prompt": "answer in the schema"}, "reply": {"tool_use": [{"name": "StructuredOutput", "input": {"wrong": 1}}]}}]`)
	reply := &streamRecorder{header: http.Header{}}
	serve(m, reply, request("answer in the schema", true, "StructuredOutput"))
	whole := []string{"message_start", "content_block_start", "content_block_delta", "content_block_stop", "message_delta", "message_stop"}
	if got := reply.events(); reply.deliveries != 1 || strings.Join(got, " ") != strings.Join(whole, " ") {
		t.Fatalf("the reply reached the client in %d deliveries as %v, want one delivery of %v, so the CLI never runs the tool before it reads message_delta", reply.deliveries, got, whole)
	}
}

type messageReply struct {
	ID         string `json:"id"`
	StopReason string `json:"stop_reason"`
	Usage      struct {
		InputTokens              int `json:"input_tokens"`
		CacheCreationInputTokens int `json:"cache_creation_input_tokens"`
		CacheReadInputTokens     int `json:"cache_read_input_tokens"`
	} `json:"usage"`
	Content []struct {
		Type string          `json:"type"`
		Text string          `json:"text"`
		ID   string          `json:"id"`
		Name string          `json:"name"`
		In   json.RawMessage `json:"input"`
	} `json:"content"`
}

func TestRulesMatchThePromptByPhraseAndRunOutAfterTheirTimes(t *testing.T) {
	m := script(t, `[
		{"when": {"prompt": "retry me"}, "times": 1, "reply": {"error": {"status": 429, "headers": {"retry-after": "0"},
			"body": {"type": "error", "error": {"type": "rate_limit_error", "message": "slow down"}}}}},
		{"when": {"prompt": "retry me"}, "reply": {"text": "Answered after the retry."}},
		{"when": {"prompt": "use two tools"}, "reply": {"tool_use": [{"name": "Write", "input": {"file_path": "a"}}, {"name": "mcp__notes__lookup", "input": {"word": "w"}}]}},
		{"when": {"prompt": "refuse"}, "reply": {"text": "No.", "stop_reason": "refusal"}},
		{"when": {"prompt": "fill the context"}, "reply": {"text": "Full.", "context_tokens": 980000}}
	]`)
	answer := func(prompt string, tools ...string) (*httptest.ResponseRecorder, messageReply) {
		rec := httptest.NewRecorder()
		m.ServeHTTP(rec, request(prompt, false, tools...))
		var reply messageReply
		_ = json.Unmarshal(rec.Body.Bytes(), &reply)
		return rec, reply
	}

	_, tools := answer("now use two tools", "Write")
	if tools.StopReason != "tool_use" || len(tools.Content) != 2 || tools.Content[1].Name != "mcp__notes__lookup" || tools.Content[0].ID == tools.Content[1].ID {
		t.Fatalf("a rule matched later in the script answered %+v, want two tool_use blocks with their own ids", tools)
	}
	side, _ := answer("retry me")
	if side.Code != http.StatusOK || strings.Contains(side.Body.String(), "Answered after the retry.") {
		t.Fatalf("a side request with no tools got a rule's reply: %d %s", side.Code, side.Body)
	}
	limited, _ := answer("retry me", "Bash")
	if limited.Code != http.StatusTooManyRequests || limited.Header().Get("retry-after") != "0" || !strings.Contains(limited.Body.String(), "rate_limit_error") {
		t.Fatalf("the first match got %d %v %s, want the scripted 429", limited.Code, limited.Header(), limited.Body)
	}
	_, retried := answer("retry me", "Bash")
	if len(retried.Content) != 1 || retried.Content[0].Text != "Answered after the retry." {
		t.Fatalf("the retry got %+v, want the next rule's text once the 429 ran out", retried)
	}
	_, refused := answer("refuse", "Bash")
	if refused.StopReason != "refusal" {
		t.Fatalf("stop_reason %q, want refusal", refused.StopReason)
	}
	_, full := answer("fill the context", "Bash")
	if u := full.Usage; u.CacheCreationInputTokens+u.CacheReadInputTokens != 980000 {
		t.Fatalf("a reply with context_tokens 980000 reported usage %+v", u)
	}
	ids := map[string]bool{tools.ID: true, retried.ID: true, refused.ID: true}
	if len(ids) != 3 {
		t.Fatalf("message ids %q, %q and %q repeat; every reply gets its own", tools.ID, retried.ID, refused.ID)
	}
}

func TestParseScriptNamesTheRuleAndTheFix(t *testing.T) {
	cases := []struct{ script, want string }{
		{`[{"when": {}, "reply": {"text": "x"}}]`, "model[0].when.prompt"},
		{`[{"when": {"prompt": "p"}, "reply": {}}]`, "model[0].reply: a reply has thinking, text, tool_use or error"},
		{`[{"when": {"prompt": "p"}, "reply": {"text": "x", "error": {"status": 429, "body": {}}}}]`, "an error reply has only error"},
		{`[{"when": {"prompt": "p"}, "reply": {"error": {"status": 200, "body": {}}}}]`, "200 is not an HTTP error status"},
		{`[{"when": {"prompt": "p"}, "reply": {"tool_use": [{"name": "Bash", "input": "ls"}]}}]`, "model[0].reply.tool_use[0].input"},
		{`[{"when": {"prompt": "p"}, "reply": {"text": "x", "stop_reason": "done"}}]`, "\"done\" is not one of"},
		{`[{"when": {"prompt": "p"}, "reply": {"text": "x", "hold": {"name": "h", "after": "content_block_stop:1"}}}]`, "its events are message_start, content_block_start:0"},
		{`[{"when": {"prompt": "p"}, "reply": {"text": "x", "hold": {"name": "h", "after": "message_start"}}},
		   {"when": {"prompt": "q"}, "reply": {"text": "y", "hold": {"name": "h", "after": "message_start"}}}]`, "model[1].reply.hold.name"},
		{`[{"when": {"prompt": "p"}, "reply": {"text": "x", "context_tokens": 1000}}]`, "model[0].reply.context_tokens"},
		{`[{"when": {"prompt": "p"}, "reply": {"txt": "x"}}]`, "unknown field"},
	}
	for _, c := range cases {
		_, err := fakeclaudeapi.ParseScript([]byte(c.script))
		if err == nil || !strings.Contains(err.Error(), c.want) {
			t.Errorf("ParseScript(%s) = %v, want an error naming %q", c.script, err, c.want)
		}
	}
}

func TestAReleaseStepNamesAHoldTheScriptDeclares(t *testing.T) {
	data := []byte(`{"queries": [{"prompt": "stream", "steps": [{"send": "go"}, {"release": "missing"}, {"end": "input"}]}],
		"model": [{"when": {"prompt": "go"}, "reply": {"text": "x", "hold": {"name": "present", "after": "message_start"}}}]}`)
	sc, err := sdkparity.ParseScenario("scenarios/turns/release.json", data, sdkparity.Manifest{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := fakeclaudeapi.ScenarioScript(sc); err == nil || !strings.Contains(err.Error(), `$.queries[0].steps[1].release: no model rule holds "missing"`) {
		t.Fatalf("ScenarioScript = %v, want the release step's path and name", err)
	}
}
