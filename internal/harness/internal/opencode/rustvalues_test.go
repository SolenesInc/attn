package opencode

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/rustvalues"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
)

type standInAnswer struct {
	Status int    `json:"status"`
	Body   string `json:"body"`
}

type standInAnswers map[string][]standInAnswer

func says(body string) []standInAnswer { return refuses(200, body) }

func refuses(status int, body string) []standInAnswer { return []standInAnswer{{status, body}} }

type standIn struct {
	*httptest.Server
	mu      sync.Mutex
	answers standInAnswers
	asked   []string
}

var callIDs = regexp.MustCompile("ses_attncall[0-9a-f]{18}")

func newStandIn(t *testing.T, answers standInAnswers) *standIn {
	s := &standIn{answers: standInAnswers{}, asked: []string{}}
	for line, queued := range answers {
		s.answers[line] = queued
	}
	s.Server = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/api/event" {
			w.(http.Flusher).Flush()
			<-r.Context().Done()
			return
		}
		body, _ := io.ReadAll(r.Body)
		line := callIDs.ReplaceAllString(r.Method+" "+r.RequestURI, "ses_attncallID")
		asked := line
		if kind := r.Header.Get("Content-Type"); kind != "" {
			asked += " " + kind + " " + callIDs.ReplaceAllString(string(body), "ses_attncallID")
		}
		s.mu.Lock()
		s.asked = append(s.asked, asked)
		queued := s.answers[line]
		if len(queued) > 1 {
			s.answers[line] = queued[1:]
		}
		s.mu.Unlock()
		if len(queued) == 0 {
			http.NotFound(w, r)
			return
		}
		w.WriteHeader(queued[0].Status)
		_, _ = w.Write([]byte(queued[0].Body))
	}))
	t.Cleanup(func() {
		s.CloseClientConnections()
		s.Close()
	})
	return s
}

func (s *standIn) was() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return slices.Clone(s.asked)
}

type toldHost struct {
	*testHost
	records *testRecords
	tools   bool
	mu      sync.Mutex
	told    []string
}

type toldEvents struct {
	harness.Events
	h *toldHost
}

func (h *toldHost) tell(format string, args ...any) {
	h.mu.Lock()
	h.told = append(h.told, fmt.Sprintf(format, args...))
	h.mu.Unlock()
}

func (h *toldHost) take() []string {
	h.mu.Lock()
	defer h.mu.Unlock()
	told := append([]string{}, h.told...)
	h.told = nil
	return told
}

func (h *toldHost) Events() harness.Events         { return toldEvents{h: h} }
func (h *toldHost) Records() harness.ServerRecords { return h.records }
func (h *toldHost) LoginEnv() []string {
	return []string{"HOME=/home/u", "XDG_STATE_HOME=", "XDG_DATA_HOME=/data/u", "MISE_STATE_DIR="}
}
func (h *toldHost) ServerTools(subject string) (harness.AgentTools, bool) {
	return harness.AgentTools{URL: "http://127.0.0.1:1/mcp?a=1&b=2", Credential: "credential of " + subject}, h.tools
}
func (h *toldHost) InvalidateModels(id harness.ID, _ harness.Kind, profile string) {
	h.tell("models %s %s", id, profile)
}
func (h *toldHost) Logf(format string, args ...any) {
	said, _, unread := strings.Cut(fmt.Sprintf(format, args...), "does not parse")
	if unread {
		said += "does not parse"
	}
	h.tell("log %s", said)
}

func from(r harness.Reporter) string { return string(r.Session()) + string(r.Terminal()) }

func (e toldEvents) Turn(r harness.Reporter, _ time.Time, t harness.TurnEvent) {
	said := "nothing"
	if t.Said != nil {
		said = fmt.Sprintf("%q", *t.Said)
	}
	e.h.tell("turn %s %d inferred=%t status=%t %q said %s", from(r), t.Turn, t.Inferred, t.Status, t.Detail, said)
}
func (e toldEvents) Replied(s harness.SessionID)             { e.h.tell("replied %s", s) }
func (e toldEvents) Named(s harness.SessionID, title string) { e.h.tell("named %s %q", s, title) }
func (e toldEvents) Compaction(s harness.SessionID, c harness.Compaction) {
	e.h.tell("compaction %s %q %d %q", s, c.Input, c.Result, c.Reason)
}
func (e toldEvents) Compacting(r harness.Reporter, active bool, trigger string) {
	e.h.tell("compacting %s %t %q", from(r), active, trigger)
}
func (e toldEvents) Prompt(r harness.Reporter, _ time.Time, p harness.Prompt) {
	e.h.tell("prompt %s %q live=%t", from(r), p.Text, p.Live)
}
func (e toldEvents) Tool(s harness.SessionID, u harness.ToolUse) error {
	e.h.tell("edited %s %s", s, strings.Join(u.EditedFiles, ","))
	return nil
}
func (e toldEvents) Usage(s harness.SessionID, source string, root bool, spent []sessioncost.Observation) {
	for _, o := range spent {
		u := o.Usage
		e.h.tell("usage %s %s root=%t %s %s in=%d out=%d read=%d write=%d cost=%v", s, source, root, o.ObservationID, o.Model, u.InputTokens, u.OutputTokens, u.CacheReadInputTokens, u.UnclassifiedCacheWriteTokens, u.ReportedCostUSD)
	}
}
func (e toldEvents) Moved(r harness.Reporter, m harness.Move) func(context.Context) error {
	e.h.tell("moved %s %s confirmed=%t forked=%t", from(r), m.Conversation, m.ServerConfirmed, m.Forked)
	return nil
}

func newToldHost(t *testing.T, state protocol.SessionState) (*toldHost, adapter) {
	base, _ := newTestHost(t)
	base.binary = "/bin/opencode"
	base.sessions.list = []*protocol.Session{
		{ID: "sess_1", ProfileID: "prof1", Agent: ID, State: state, Directory: "/work"},
		{ID: "sess_far", ProfileID: "prof2", Agent: ID},
	}
	base.sessions.holders["prof1:ses_root"] = "sess_1"
	base.sessions.conversations["sess_1"] = "ses_root"
	base.sessions.conversations["sess_far"] = "ses_elsewhere"
	h := &toldHost{testHost: base, records: &testRecords{}}
	a := New(func(string) harness.Host { return h }).(adapter)
	t.Cleanup(a.Stop)
	return h, a
}

func orError(err error) string {
	if err != nil {
		return "error: " + err.Error()
	}
	return "ok"
}

type requested struct {
	Answers standInAnswers `json:"answers"`
	Asked   []string       `json:"asked"`
	Got     string         `json:"got"`
}

func requests(t *testing.T) map[string]requested {
	const odd = "ses a/b?c&d<é>%"
	ctx := context.Background()
	played := map[string]requested{}
	play := func(name string, answers standInAnswers, call func(at endpoint) string) {
		if answers == nil {
			answers = standInAnswers{}
		}
		s := newStandIn(t, answers)
		got := call(endpoint{URL: s.URL + "/", Password: "secret"})
		played[name] = requested{Answers: answers, Asked: s.was(), Got: got}
	}
	session := func(id string) func(endpoint) string {
		return func(at endpoint) string { _, err := at.session(ctx, id); return orError(err) }
	}
	play("session", nil, session(odd))
	play("session unauthorized", standInAnswers{"GET /api/session/ses_a": refuses(401, "{}")}, session("ses_a"))
	play("session failed", standInAnswers{"GET /api/session/ses_a": refuses(500, "  \"broken\"\n")}, session("ses_a"))
	play("create", standInAnswers{"POST /api/session": says(`{"data":null}`)}, func(at endpoint) string {
		_, err := at.createSession(ctx, createSession{ID: "ses_a", Location: location{Directory: "/a&b"}, Model: &modelRef{ProviderID: "p", ID: "m"}, Metadata: map[string]string{"attn": "s"}, Permissions: everything("deny")})
		return orError(err)
	})
	play("archive", standInAnswers{"PATCH /api/session/ses_a": says("")}, func(at endpoint) string { return orError(at.archive(ctx, "ses_a")) })
	play("sessions", standInAnswers{
		"GET /api/session?parentID=a+b%26":                 says(`{"data":[{"id":"one"}],"cursor":{"next":"x/y="}}`),
		"GET /api/session?cursor=x%2Fy%3D&parentID=a+b%26": says(`{"data":[{"id":"two"}]}`),
	}, func(at endpoint) string {
		listed, err := at.sessions(ctx, url.Values{"parentID": {"a b&"}})
		got := orError(err)
		for _, one := range listed {
			got += " " + one.ID
		}
		return got
	})
	play("delete", standInAnswers{"DELETE /api/session/ses_a": says("")}, func(at endpoint) string { return orError(at.deleteSession(ctx, "ses_a")) })
	play("synthetic", nil, func(at endpoint) string {
		return orError(at.synthetic(ctx, odd, message{ID: "msg_1", Text: "a <b> & \xe2\x80\xa8 \"é\"", Resume: true, Delivery: "steer"}))
	})
	play("prompt", standInAnswers{"POST /api/session/ses_a/prompt": says("{}")}, func(at endpoint) string { return orError(at.prompt(ctx, "ses_a", message{ID: "m", Text: "t"})) })
	play("permissions", standInAnswers{"GET /api/session/ses_a/permission": says(`{"data":[{"id":"p","action":"shell","resources":["a","b"]}]}`)}, func(at endpoint) string {
		asked, err := at.permissions(ctx, "ses_a")
		return orError(err) + " " + asked[0].detail()
	})
	play("allow once", nil, func(at endpoint) string { return orError(at.allowOnce(ctx, permission{ID: "per/1", SessionID: odd})) })
	play("interrupt", standInAnswers{"POST /api/session/ses_a/interrupt?resume=false": says(`{"interrupted":true}`)}, func(at endpoint) string {
		interrupted, err := at.interrupt(ctx, "ses_a")
		return fmt.Sprint(orError(err), " ", interrupted)
	})
	play("messages", nil, func(at endpoint) string {
		_, err := at.messages(ctx, "ses_a", "desc", "", "user", 2)
		return orError(err)
	})
	play("messages after", nil, func(at endpoint) string {
		_, err := at.messages(ctx, "ses_a", "desc", "c=1&", "", 2)
		return orError(err)
	})
	play("models", standInAnswers{"GET /api/model": says(`{"data":[{"id":"m/1","providerID":"p","name":"M","variants":[{"id":"low"},{"id":"high"}]},{"id":"n","providerID":"q"}]}`)}, func(at endpoint) string {
		listed, err := listModels(ctx, at)
		printed, _ := json.Marshal(listed.List)
		return orError(err) + " " + string(printed) + " " + listed.Detail
	})
	play("reload", nil, func(at endpoint) string { return orError(at.reload(ctx)) })
	return played
}

type readMessage struct {
	Message string `json:"message"`
	Events  string `json:"events"`
}

func readMessages(t *testing.T) []readMessage {
	var read []readMessage
	for _, text := range []string{
		`{"id":"msg_rooti","type":"synthetic","text":"instructions"}`,
		`{"id":"m","type":"user","text":"hello <b>","time":{"created":1700000000123}}`,
		`{"id":"m","type":"user","payload":{"text":"from the payload"},"time":{"created":-1500}}`,
		`{"id":"m","type":"synthetic","text":"attn said","payload":{"text":"other"},"time":{"created":0}}`,
		`{"id":"m","type":"user","text":"","time":{"created":253402300800000}}`,
		`{"id":"m","type":"assistant","content":[{"type":"text","text":"half"}],"time":{"created":5}}`,
		`{"id":"m","type":"assistant","content":[{"type":"reasoning","text":"thinks"},{"type":"text","text":"says"},{"type":"other","text":"no"},{"type":"tool","id":"c1","name":"shell","state":{"status":"completed","input":{"command":"ls -l","n":[1,2.50]},"content":[{"text":"a"},{"text":"b"}]}},{"type":"tool","id":"c2","name":"edit","state":{"status":"error","input":"words","error":{"message":"no such file"}}},{"type":"tool","id":"c3","name":"none","state":{"status":"running"}},{"type":"tool","id":"c4","name":"nulls","state":{"status":"completed","input":null,"content":null,"error":null}}],"time":{"created":1700000000000,"completed":1700000001000}}`,
		`{"id":"m","type":"idle","outcome":"failed","error":{"type":"rate","message":"wait"},"time":{"created":7}}`,
		`{"id":"m","type":"idle","outcome":"failed","error":{"type":"rate"},"time":{"created":7}}`,
		`{"id":"m","type":"idle","outcome":"failed","time":{"created":7}}`,
		`{"id":"m","type":"idle","outcome":"interrupted","time":{"created":7}}`,
		`{"id":"m","type":"idle","outcome":"succeeded","time":{"created":7}}`,
		`{"id":"m","type":"compaction"}`,
	} {
		var m serverMessage
		if err := json.Unmarshal([]byte(text), &m); err != nil {
			t.Fatal(err)
		}
		got := "open"
		if events, open := messageEvents("ses_root", m); !open {
			got = ""
			for _, e := range events {
				got += fmt.Sprintf("%s %s %q %q %s %s %t\n", e.Timestamp, e.Kind, e.Role, e.Text, e.ToolName, e.ToolCallID, e.IsError)
			}
		}
		read = append(read, readMessage{Message: text, Events: got})
	}
	return read
}

type extraction struct {
	Text   string `json:"text"`
	Schema string `json:"schema"`
	Found  bool   `json:"found"`
	JSON   string `json:"json"`
}

func extractions() []extraction {
	var all []extraction
	for _, text := range []string{
		"", ` {"a":1} `, "[1]", "3", `"words"`, "null", "plain words",
		`say {"a": {"b": [1]}} and more`, `first [1] then {"a":2}`, `{broken {"a":1}`, "[[1,2],",
		"```json\n{\"a\":1}\n```", "```\nnot json\n```\n```\n[2]\n```",
		"```json {\"a\":1}```", "```json\n{\"a\":1}", "é {\"é\":\"\xe2\x80\xa8\"} é", "it is true", "in all 12 of them", `{"a":1}{"b":2}`,
		`{"a":01}`, `{"a":"\ud` + `800"}`, `tail {"a":1`,
	} {
		for _, schema := range []string{`{"type":"object"}`, `{"type":"array"}`, `{"type":"string"}`, "{}", `{"type":["object"]}`, "broken"} {
			found, ok := extractStructuredJSON(text, []byte(schema))
			all = append(all, extraction{Text: text, Schema: schema, Found: ok, JSON: string(found)})
		}
	}
	return all
}

func placed(r *runtime, text string) string {
	password, _ := os.ReadFile(filepath.Join(r.profileDir("prof1"), "password"))
	if len(password) > 0 {
		text = strings.ReplaceAll(text, string(password), "PASSWORD")
	}
	text = strings.ReplaceAll(text, r.socketDir(), "SOCKETS")
	return strings.ReplaceAll(text, r.host.DataDir(), "DATA")
}

type launched struct {
	Conversation string         `json:"conversation"`
	Model        string         `json:"model"`
	Effort       string         `json:"effort"`
	Prompt       string         `json:"prompt"`
	Off          bool           `json:"off"`
	Tools        bool           `json:"tools"`
	Answers      standInAnswers `json:"answers"`
	Asked        []string       `json:"asked"`
	Started      []string       `json:"started"`
	Command      []string       `json:"command"`
	Failure      string         `json:"failure"`
}

var instructions = regexp.MustCompile(`(synthetic application/json \{"id":"[^"]*","text":").*(","resume":false\}$)`)

func launches(t *testing.T) map[string]launched {
	root := "/api/session/" + rootID(harness.LaunchRequest{Session: "sess_1"})
	created := func(session string) standInAnswers {
		return standInAnswers{
			"GET /api/session":                    says("{}"),
			"GET /api/session?archived=true":      says(`{"data":[{"id":"ses_attncallold"},{"id":"ses_other"}]}`),
			"DELETE /api/session/ses_attncallold": says(""),
			"POST /api/session":                   says(`{"data":{"id":"x","location":{"directory":"/work"},"metadata":{"attn":"` + session + `"}}}`),
			"GET /api/session/ses_there":          says(`{"data":{"id":"ses_there"}}`),
			"POST " + root + "/synthetic":         says("{}"),
			"POST " + root + "/prompt":            says("{}"),
		}
	}
	all := map[string]launched{
		"new":               {Model: "p/m", Effort: "high", Prompt: " do <it> ", Tools: true, Answers: created("sess_1")},
		"new without tools": {Answers: created("sess_1")},
		"another launch":    {Answers: created("sess_2")},
		"resumed":           {Conversation: "ses_there", Off: true, Answers: created("")},
		"gone":              {Conversation: "ses_gone", Answers: created("")},
		"other profile":     {Conversation: "ses_elsewhere", Answers: created("")},
		"no provider":       {Model: "m", Answers: created("sess_1")},
		"off":               {Off: true, Answers: created("sess_1")},
	}
	for name, l := range all {
		h, a := newToldHost(t, protocol.SessionStateIdle)
		s := newStandIn(t, l.Answers)
		h.enabled, h.tools = !l.Off, l.Tools
		h.mcpServers = []harness.MCPServer{
			{Name: "Attn", URL: "http://never"},
			{Name: "far", URL: "https://far/v1?a&b", Headers: map[string]string{"X-Key": "Bearer ${KEY}"}},
			{Name: "near", Command: "near", Args: []string{"-x"}, Env: map[string]string{"B": "2", "A": "${A}"}},
			{Name: "neither"},
		}
		dir := a.r.profileDir("prof1")
		if err := os.MkdirAll(dir, 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(dir, "opencode.db"), []byte("there"), 0o600); err != nil {
			t.Fatal(err)
		}
		l.Started, l.Command = []string{}, []string{}
		h.terminals.onStart = func(spec harness.TerminalSpec) error {
			l.Started = append(l.Started, string(spec.ID), spec.Agent, spec.Label, spec.Dir, spec.Executable)
			l.Started = append(append(l.Started, spec.Argv...), spec.Env...)
			return os.WriteFile(filepath.Join(dir, "address.json"), []byte(`{"url":"`+s.URL+`"}`+"\n"), 0o600)
		}
		cmd, err := a.Launch(context.Background(), harness.LaunchRequest{Session: "sess_1", Terminal: "term_1", Profile: "prof1", Dir: "/work/", Conversation: l.Conversation, InitialPrompt: l.Prompt, Options: harness.LaunchOptions{Model: l.Model, Effort: l.Effort}})
		l.Failure = orError(err)
		if err == nil {
			launch, err := os.ReadFile(a.r.launchFile("term_1"))
			if err != nil {
				t.Fatal(err)
			}
			for _, word := range append(append(slices.Clone(cmd.Argv), cmd.Env...), cmd.Executable, cmd.Dir, fmt.Sprint(cmd.LoginShell)) {
				word = strings.ReplaceAll(strings.ReplaceAll(word, string(launch), "LAUNCH"), s.URL, "URL")
				l.Command = append(l.Command, placed(a.r, word))
			}
		}
		for i, word := range l.Started {
			l.Started[i] = placed(a.r, word)
		}
		for _, asked := range s.was() {
			l.Asked = append(l.Asked, instructions.ReplaceAllString(asked, "${1}INSTRUCTIONS${2}"))
		}
		if l.Asked == nil {
			l.Asked = []string{}
		}
		all[name] = l
	}
	return all
}

type followed struct {
	Working bool              `json:"working"`
	Yolo    bool              `json:"yolo"`
	Compact map[string]string `json:"compact"`
	Answers standInAnswers    `json:"answers"`
	Events  []string          `json:"events"`
	Told    [][]string        `json:"told"`
	Asked   []string          `json:"asked"`
}

func follows(t *testing.T) map[string]followed {
	event := func(kind, data string) string { return `{"type":"` + kind + `","data":` + data + "}" }
	connected := []string{event("server.connected", "{}")}
	spent := says(`{"data":{"id":"ses_root","model":{"providerID":"p","id":"m"},"cost":0.25,"tokens":{"input":10,"output":5,"reasoning":2,"cache":{"read":3,"write":4}}}}`)
	child := says(`{"data":{"id":"ses_child","parentID":"ses_root"}}`)
	none := says(`{"data":[]}`)
	last := func(kind string) string {
		return "GET /api/session/ses_root/message?limit=1&order=desc&type=" + kind
	}
	one := func(message string) []standInAnswer { return says(`{"data":[` + message + "]}") }
	quiet := func(more standInAnswers) standInAnswers {
		answers := standInAnswers{
			"GET /api/session/active":              says(`{"data":{}}`),
			"GET /api/session/ses_root/permission": none,
			"GET /api/session/ses_root/form":       none,
			"GET /api/session?parentID=ses_root":   none,
			"GET /api/session/ses_root":            spent,
			last("idle"):                           none,
			last("assistant"):                      none,
			last("user"):                           none,
			last("synthetic"):                      none,
		}
		for line, answer := range more {
			answers[line] = answer
		}
		return answers
	}
	compacting := map[string]string{"ses_root": "cmp_1"}
	connectedAsItEnds := append(slices.Clone(connected), event("session.execution.succeeded", `{"sessionID":"ses_root"}`))
	said := one(`{"id":"a","content":[{"type":"text","text":"said"}],"time":{"created":8}}`)
	all := map[string]followed{
		"a turn": {
			Compact: compacting,
			Answers: standInAnswers{"GET /api/session/ses_root": spent, "GET /api/session/ses_child": child},
			Events: []string{
				event("model.updated", "{}"),
				event("session.created", `{"sessionID":"ses_new","parentID":"ses_child"}`),
				event("session.execution.started", `{"sessionID":"ses_root"}`),
				event("session.execution.started", `{"sessionID":"ses_new"}`),
				event("session.text.ended", `{"sessionID":"ses_root","text":"all \"done\""}`),
				event("session.text.ended", `{"sessionID":"ses_child","text":"not this"}`),
				event("session.inbox.enqueued", `{"sessionID":"ses_root","inboxID":"i1","item":{"type":"user","payload":{"text":"and then"}}}`),
				event("session.inbox.enqueued", `{"sessionID":"ses_root","inboxID":"i2","item":{"type":"synthetic","payload":{"text":"mail"}}}`),
				event("session.inbox.enqueued", `{"sessionID":"ses_root","inboxID":"i3","item":{"type":"user","payload":{"text":"never"}}}`),
				event("session.inbox.cancelled", `{"sessionID":"ses_root","inboxID":"i3"}`),
				event("session.inbox.delivered", `{"sessionID":"ses_root","inboxID":"i1"}`),
				event("session.inbox.delivered", `{"sessionID":"ses_root","inboxID":"i2"}`),
				event("session.inbox.delivered", `{"sessionID":"ses_root","inboxID":"i3"}`),
				event("permission.asked", `{"id":"per_1","sessionID":"ses_new","action":"shell","resources":["npm test","ls"]}`),
				event("permission.asked", `{"id":"per_2","sessionID":"ses_root","action":"shell","resources":3}`),
				event("permission.replied", `{"requestID":"per_0","sessionID":"ses_new"}`),
				event("form.created", `{"form":{"id":"frm_1","sessionID":"ses_child","title":"Pick"}}`),
				event("form.created", `{"form":{"id":"","sessionID":"ses_child","title":"Pick"}}`),
				event("permission.replied", `{"requestID":"per_1","sessionID":"ses_new"}`),
				event("form.cancelled", `{"id":"frm_1","sessionID":"ses_child"}`),
				event("session.renamed", `{"sessionID":"ses_root","title":"  A name "}`),
				event("session.renamed", `{"sessionID":"ses_root","title":"  "}`),
				event("session.tool.input.started", `{"sessionID":"ses_root","id":"c1","name":"write"}`),
				event("session.tool.called", `{"sessionID":"ses_root","id":"c1","input":{"path":"a/../b.go"}}`),
				event("session.tool.success", `{"sessionID":"ses_root","id":"c1"}`),
				event("session.tool.called", `{"sessionID":"ses_child","id":"c2","name":"edit","input":{"path":"/tmp/c.go"}}`),
				event("session.tool.success", `{"sessionID":"ses_child","id":"c2"}`),
				event("session.tool.called", `{"sessionID":"ses_root","id":"c3","name":"edit","input":"words"}`),
				event("session.tool.called", `{"sessionID":"ses_root","id":"c4","name":"edit","input":{"path":"/never"}}`),
				event("session.tool.failed", `{"sessionID":"ses_root","id":"c4"}`),
				event("session.tool.success", `{"sessionID":"ses_root","id":"c4"}`),
				event("session.compaction.started", `{"sessionID":"ses_root","reason":"auto"}`),
				event("session.compaction.ended", `{"sessionID":"ses_root","reason":"auto"}`),
				event("session.compaction.failed", `{"sessionID":"ses_root","reason":"manual","error":{"type":"full"}}`),
				event("session.execution.succeeded", `{"sessionID":"ses_child"}`),
				event("session.execution.succeeded", `{"sessionID":"ses_root"}`),
				event("session.execution.failed", `{"sessionID":"ses_root","error":{"type":"rate","message":"wait"}}`),
				event("session.execution.interrupted", `{"sessionID":"ses_root","reason":"user"}`),
				event("session.text.ended", `{"sessionID":"ses_gone","text":"x"}`),
				event("session.text.ended", `{"sessionID":7}`),
				event("session.text.ended", "{}"),
				event("session.unheard", `{"sessionID":"ses_root"}`),
				event("session.deleted", `{"sessionID":"ses_root"}`),
			},
		},
		"allowed without asking": {
			Yolo:    true,
			Compact: compacting,
			Answers: standInAnswers{
				"GET /api/session/ses_root":                         spent,
				"POST /api/session/ses_root/permission/per_1/reply": says("{}"),
				"POST /api/session/ses_root/permission/per_3/reply": refuses(500, "no"),
			},
			Events: []string{
				event("permission.asked", `{"id":"per_1","sessionID":"ses_root","action":"shell"}`),
				event("permission.asked", `{"id":"per_gone","sessionID":"ses_root","action":"shell"}`),
				event("permission.asked", `{"id":"per_2","sessionID":"ses_root","action":"must","metadata":{"required":true}}`),
				event("permission.replied", `{"requestID":"per_2","sessionID":"ses_root"}`),
				event("permission.asked", `{"id":"per_3","sessionID":"ses_root","action":"shell","resources":["x"]}`),
				event("session.compaction.failed", `{"sessionID":"ses_root","reason":"manual","error":{"type":"full","message":"why"}}`),
			},
		},
		"deleted while compacting": {
			Compact: compacting,
			Answers: standInAnswers{},
			Events:  []string{event("session.deleted", `{"sessionID":"ses_root"}`)},
		},
		"connected, nothing known":         {Working: true, Events: connected, Answers: quiet(nil)},
		"connected, idle":                  {Events: connected, Answers: quiet(nil)},
		"connected, running":               {Events: connected, Answers: quiet(standInAnswers{"GET /api/session/active": says(`{"data":{"ses_root":{}}}`)})},
		"connected, no conversation":       {Working: true, Events: connected, Compact: compacting, Answers: standInAnswers{"GET /api/session/active": says(`{"data":{}}`)}},
		"connected, server refuses":        {Working: true, Events: connected, Answers: standInAnswers{"GET /api/session/active": refuses(500, "no")}},
		"connected, asks unread":           {Working: true, Events: connected, Answers: quiet(standInAnswers{"GET /api/session/ses_root/form": refuses(500, "no")})},
		"connected, end unread":            {Working: true, Events: connected, Answers: quiet(standInAnswers{last("user"): refuses(500, "no")})},
		"connected as it ends":             {Working: true, Events: connectedAsItEnds, Answers: quiet(standInAnswers{last("idle"): one(`{"id":"i","outcome":"succeeded","time":{"created":9}}`), last("assistant"): said})},
		"connected as it ends, end unread": {Working: true, Events: connectedAsItEnds, Answers: quiet(standInAnswers{last("assistant"): said, last("user"): refuses(500, "no")})},
		"connected, a child asks": {Working: true, Events: connected, Answers: quiet(standInAnswers{
			"GET /api/session?parentID=ses_root":    says(`{"data":[{"id":"ses_child"},{"id":"ses_gone"}]}`),
			"GET /api/session?parentID=ses_child":   none,
			"GET /api/session/ses_child/permission": says(`{"data":[{"id":"per_1","sessionID":"ses_child","action":"shell"}]}`),
			"GET /api/session/ses_child/form":       none,
		})},
		"connected, succeeded": {Working: true, Events: connected, Answers: quiet(standInAnswers{
			last("idle"):      one(`{"id":"i","outcome":"succeeded","time":{"created":9}}`),
			last("assistant"): one(`{"id":"a","content":[{"type":"text","text":"first"},{"type":"text","text":"said"},{"type":"tool"}],"time":{"created":8}}`),
			last("user"):      one(`{"id":"u","time":{"created":7}}`),
		})},
		"connected, said before the prompt": {Working: true, Events: connected, Answers: quiet(standInAnswers{
			last("idle"):      one(`{"id":"i","outcome":"succeeded","time":{"created":9}}`),
			last("assistant"): one(`{"id":"a","content":[{"type":"text","text":"old"}],"time":{"created":6}}`),
			last("synthetic"): one(`{"id":"u","time":{"created":7}}`),
		})},
		"connected, failed":      {Working: true, Events: connected, Answers: quiet(standInAnswers{last("idle"): one(`{"id":"i","outcome":"failed","error":{"type":"rate","message":"wait"},"time":{"created":9}}`)})},
		"connected, interrupted": {Working: true, Events: connected, Answers: quiet(standInAnswers{last("idle"): one(`{"id":"i","outcome":"interrupted","time":{"created":9}}`)})},
		"connected, cut short": {Working: true, Events: connected, Answers: quiet(standInAnswers{
			last("idle"): one(`{"id":"i","outcome":"succeeded","time":{"created":5}}`),
			last("user"): one(`{"id":"u","time":{"created":7}}`),
		})},
		"connected, only instructed":    {Working: true, Events: connected, Answers: quiet(standInAnswers{last("synthetic"): one(`{"id":"msg_rooti","time":{"created":7}}`)})},
		"connected, compacted":          {Events: connected, Compact: compacting, Answers: quiet(standInAnswers{last("compaction"): one(`{"id":"` + messageID("cmp_1") + `"}`)})},
		"connected, another compaction": {Events: connected, Compact: compacting, Answers: quiet(standInAnswers{last("compaction"): one(`{"id":"other"}`)})},
		"connected, compaction unread":  {Events: connected, Compact: compacting, Answers: quiet(standInAnswers{last("compaction"): refuses(500, "no")})},
	}
	for name, f := range all {
		state := protocol.SessionStateIdle
		if f.Working {
			state = protocol.SessionStateWorking
		}
		h, a := newToldHost(t, protocol.SessionState(state))
		s := newStandIn(t, f.Answers)
		h.sessions.unprompted["sess_1"] = f.Yolo
		server := attachTestServer(t, h.testHost, a, "prof1", s.Server, "opencode")
		if f.Compact == nil {
			f.Compact = map[string]string{}
		}
		for conversation, input := range f.Compact {
			a.r.compacting(conversation, pendingCompaction{profile: "prof1", session: "sess_1", input: input})
		}
		follower := &follower{r: a.r, s: server, at: endpoint{URL: s.URL, Password: "secret"}, gen: server.inst.Gen(), parents: map[string]string{}, turns: map[string]*turn{}, queued: map[string]queuedItem{}, calls: map[string]trackedCall{}}
		for _, data := range f.Events {
			var e serverEvent
			if err := json.Unmarshal([]byte(data), &e); err != nil {
				t.Fatal(data, err)
			}
			follower.handle(context.Background(), e)
			f.Told = append(f.Told, h.take())
		}
		follower.serverGone()
		f.Told = append(f.Told, h.take())
		f.Asked = s.was()
		all[name] = f
	}
	return all
}

type delivered struct {
	Compact bool            `json:"compact"`
	User    bool            `json:"user"`
	Turn    harness.TurnUse `json:"turn"`
	Asks    bool            `json:"asks"`
	Answers standInAnswers  `json:"answers"`
	Asked   []string        `json:"asked"`
	Told    []string        `json:"told"`
	Got     string          `json:"got"`
}

func deliveries(t *testing.T) map[string]delivered {
	idle, running := says(`{"data":{}}`), says(`{"data":{"ses_root":{}}}`)
	const active, prompt, synthetic = "GET /api/session/active", "POST /api/session/ses_root/prompt", "POST /api/session/ses_root/synthetic"
	const stop, inbox, recent = "POST /api/session/ses_root/interrupt?resume=false", "GET /api/session/ses_root/inbox", "GET /api/session/ses_root/message?limit=50&order=desc"
	const compact = "POST /api/session/ses_root/compact"
	none, there, taken := says(`{"data":[]}`), says(`{"data":[{"id":"`+messageID("in_1")+`"}]}`), says("{}")
	all := map[string]delivered{
		"queued":                 {User: true, Answers: standInAnswers{active: idle, prompt: taken}},
		"queued behind a turn":   {Answers: standInAnswers{active: running, synthetic: taken}},
		"steered":                {User: true, Turn: harness.Steer, Answers: standInAnswers{active: running, prompt: taken}},
		"steered, no turn":       {Turn: harness.Steer, Answers: standInAnswers{active: idle, synthetic: taken}},
		"interrupting":           {Turn: harness.Interrupt, Answers: standInAnswers{active: slices.Concat(running, running, idle), inbox: none, recent: none, stop: taken, synthetic: taken}},
		"interrupting, in inbox": {Turn: harness.Interrupt, Answers: standInAnswers{active: running, inbox: there}},
		"interrupting, placed":   {Turn: harness.Interrupt, Answers: standInAnswers{active: running, inbox: none, recent: there}},
		"interrupting, refused":  {Turn: harness.Interrupt, Answers: standInAnswers{active: running, inbox: none, recent: none, stop: refuses(500, "no")}},
		"an approval is open":    {Asks: true, Answers: standInAnswers{}},
		"no answer":              {Answers: standInAnswers{active: refuses(500, "no")}},
		"no conversation":        {Answers: standInAnswers{active: idle}},
		"compacting":             {Compact: true, Answers: standInAnswers{active: idle, compact: taken}},
		"compacting, busy":       {Compact: true, Answers: standInAnswers{active: running}},
		"compacting, refused":    {Compact: true, Answers: standInAnswers{active: idle, compact: refuses(500, "no")}},
		"compacting, no answer":  {Compact: true, Answers: standInAnswers{active: refuses(500, "no")}},
	}
	for name, d := range all {
		h, a := newToldHost(t, protocol.SessionStateIdle)
		s := newStandIn(t, d.Answers)
		attachTestServer(t, h.testHost, a, "prof1", s.Server, "opencode")
		in := harness.Input{ID: "in_1", Text: "do <it>", Turn: d.Turn, PendingApproval: d.Asks}
		if d.User {
			in.Voice = harness.VoiceUser
		}
		conversation := a.Conversation(harness.SessionFacts{Lifetime: harness.InServer, Profile: "prof1", Session: "sess_1", Conversation: "ses_root"})
		deliver := conversation.Deliver
		if d.Compact {
			deliver = conversation.Compact
		}
		custody := deliver(context.Background(), in)
		pending, _ := a.r.compacted("ses_root")
		d.Got = fmt.Sprintf("%d %q %d at=%t pending=%s", custody.Outcome, custody.Reason, custody.TookAs, !custody.At.IsZero(), pending.input)
		d.Asked, d.Told = s.was(), h.take()
		all[name] = d
	}
	return all
}

type asked struct {
	System  string         `json:"system"`
	Input   string         `json:"input"`
	Schema  string         `json:"schema"`
	Model   string         `json:"model"`
	Effort  string         `json:"effort"`
	Dir     string         `json:"dir"`
	Answers standInAnswers `json:"answers"`
	Asked   []string       `json:"asked"`
	Got     string         `json:"got"`
}

func oneShots(t *testing.T) map[string]asked {
	answers := func(created, generated []standInAnswer) standInAnswers {
		return standInAnswers{
			"POST /api/session":                         created,
			"PATCH /api/session/ses_attncallID":         says("{}"),
			"POST /api/session/ses_attncallID/generate": generated,
			"DELETE /api/session/ses_attncallID":        says("{}"),
		}
	}
	created := says(`{"data":{"id":"ses_attncallID","model":{"providerID":"p","id":"m"}}}`)
	bare := says(`{"data":{"id":"ses_attncallID"}}`)
	said := func(text string) []standInAnswer {
		quoted, _ := json.Marshal(text)
		return says(`{"data":{"text":` + string(quoted) + `,"cost":0.5,"tokens":{"input":10,"output":5,"reasoning":2,"cache":{"read":3,"write":4}}}}`)
	}
	const object = ` {"type":"object"} `
	all := map[string]asked{
		"words":        {Input: " in ", Model: "p/m", Effort: "low", Dir: "/work/../w", Answers: answers(created, said(" words \n"))},
		"in no folder": {System: " be brief ", Input: "in", Schema: " ", Answers: answers(bare, said("words"))},
		"structured":   {System: "system", Input: "in", Schema: object, Model: "p/m", Dir: "/w", Answers: answers(created, said(`so: {"a":1}.`))},
		"unstructured": {Input: "in", Schema: object, Model: "p/m", Dir: "/w", Answers: answers(created, said("[1]"))},
		"limited":      {Input: "in", Model: "p/m", Dir: "/w", Answers: answers(created, refuses(429, "rate limit exceeded"))},
		"not created":  {Input: "in", Model: "p/m", Dir: "/w", Answers: answers(refuses(500, "no"), said(""))},
		"no provider":  {Input: "in", Model: "m", Dir: "/w", Answers: standInAnswers{}},
		"only effort":  {Input: "in", Effort: "low", Dir: "/w", Answers: standInAnswers{}},
	}
	for name, o := range all {
		h, a := newToldHost(t, protocol.SessionStateIdle)
		s := newStandIn(t, o.Answers)
		attachTestServer(t, h.testHost, a, "prof1", s.Server, "/bin/opencode")
		result, err := a.Run(context.Background(), harness.OneShotRequest{Profile: "prof1", Model: o.Model, Effort: o.Effort, System: o.System, Input: o.Input, Schema: json.RawMessage(o.Schema), Dir: o.Dir})
		u := result.Usage
		o.Got = fmt.Sprintf("%s: %s %q %s %q %d %d %d %d %v %d", orError(err), result.Model, result.Text, string(result.Structured), result.FailureOutput, u.In, u.Out, u.CacheRead, u.CacheWrite, u.CostUSD, u.Turns)
		o.Asked = s.was()
		for i, line := range o.Asked {
			o.Asked[i] = placed(a.r, line)
		}
		all[name] = o
	}
	return all
}

type routed struct {
	Method  string         `json:"method"`
	Path    string         `json:"path"`
	Launch  string         `json:"launch"`
	Body    string         `json:"body"`
	Answers standInAnswers `json:"answers"`
	Status  int            `json:"status"`
	Said    string         `json:"said"`
	Told    []string       `json:"told"`
	Shows   string         `json:"shows"`
}

func routes(t *testing.T) map[string]routed {
	to := func(id string) string { return `{"type":"session","sessionID":"` + id + `"}` }
	route := func(body string, answers standInAnswers) routed {
		return routed{Method: "POST", Path: "/route", Launch: "launch1", Body: body, Answers: answers}
	}
	info := func(rest string) []standInAnswer { return says(`{"data":{` + rest + "}}") }
	deep := standInAnswers{}
	for depth := range maxParents + 2 {
		deep[fmt.Sprintf("GET /api/session/ses_%d", depth)] = info(fmt.Sprintf(`"id":"ses_%d","parentID":"ses_%d"`, depth, depth+1))
	}
	there := info(`"id":"ses_2"`)
	stale, elsewhere, reading := route(to("ses_2"), standInAnswers{}), route(to("ses_2"), standInAnswers{}), route(to("ses_2"), standInAnswers{})
	stale.Launch, elsewhere.Path, reading.Method = "launch0", "/other", "GET"
	all := map[string]routed{
		"moved":      route(to("ses_2"), standInAnswers{"GET /api/session/ses_2": there}),
		"forked":     route(to("ses_2"), standInAnswers{"GET /api/session/ses_2": info(`"id":"ses_2","fork":{"sessionID":"ses_1"}`)}),
		"the same":   route(to("ses_1"), standInAnswers{"GET /api/session/ses_1": info(`"id":"ses_1"`)}),
		"a subagent": route(to("ses_c"), standInAnswers{"GET /api/session/ses_c": info(`"id":"ses_c","parentID":"ses_2"`), "GET /api/session/ses_2": there}),
		"home":       route(`{"type":"home"} and more`, standInAnswers{}),
		"no such":    route(to("ses_2"), standInAnswers{}),
		"too deep":   route(to("ses_0"), deep),
		"refused":    route(to("ses_2"), standInAnswers{"GET /api/session/ses_2": refuses(500, "no")}),
		"not JSON":   route("words", standInAnswers{}),
		"nothing":    route("", standInAnswers{}),
		"stale":      stale,
		"elsewhere":  elsewhere,
		"reading":    reading,
	}
	for name, r := range all {
		h, a := newToldHost(t, protocol.SessionStateIdle)
		s := newStandIn(t, r.Answers)
		attachTestServer(t, h.testHost, a, "prof1", s.Server, "opencode")
		if _, err := a.r.openView("term_1", "prof1", "ses_1", "launch1"); err != nil {
			t.Fatal(err)
		}
		a.r.mu.Lock()
		v := a.r.views["term_1"]
		a.r.mu.Unlock()
		rec := httptest.NewRecorder()
		req := httptest.NewRequest(r.Method, r.Path, strings.NewReader(r.Body))
		req.Header.Set(launchHeader, r.Launch)
		a.r.report(v, rec, req)
		r.Status, r.Told = rec.Code, h.take()
		if r.Status != http.StatusBadRequest {
			r.Said = rec.Body.String()
		}
		a.r.mu.Lock()
		r.Shows = v.shows
		a.r.mu.Unlock()
		all[name] = r
	}
	return all
}

func named(t *testing.T) map[string]string {
	_, a := newToldHost(t, protocol.SessionStateIdle)
	pinned := func(model, effort string) string {
		ref, err := pinnedModel(model, effort)
		if err != nil || ref == nil {
			return orError(err)
		}
		return ref.ProviderID + "|" + ref.ID + "|" + ref.Variant
	}
	_, unnamed, unknown := a.IdentifyCall(toolSubject("prof1"), json.RawMessage(`{"other":1}`))
	_, held, none := a.IdentifyCall(toolSubject(machineScope), json.RawMessage(`{"ai.opencode/sessionID":" ses_x "}`))
	_, who, perCall, _ := a.Authenticate(toolSubject("prof1"), nil)
	return map[string]string{
		"root":            rootID(harness.LaunchRequest{Session: "sess_1"}),
		"message":         messageID("in_1"),
		"instructions":    instructionsID("ses_attn1"),
		"socket":          placed(a.r, a.r.viewSocket("term_1")),
		"launch file":     placed(a.r, a.r.launchFile("term_1")),
		"profile dir":     placed(a.r, a.r.profileDir("prof1")),
		"machine dir":     placed(a.r, a.r.profileDir(machineScope)),
		"server terminal": string(serverTerminal("prof1")),
		"pinned":          pinned("p/m/n", "high"),
		"pinned nothing":  pinned("", ""),
		"pinned effort":   pinned("", "high"),
		"pinned no model": pinned("p/", ""),
		"pinned quoted":   pinned(`"q"`, ""),
		"who":             fmt.Sprint(who, " ", perCall),
		"unnamed":         fmt.Sprintf("%s|%s|%s|%s", unnamed, unknown.Code, unknown.Message, unknown.Fix),
		"no session":      fmt.Sprintf("%s|%s|%s|%s", held, none.Code, none.Message, none.Fix),
		"no compaction":   orError(a.Conversation(harness.SessionFacts{}).CanCompact()),
		"missing":         missing("ses_a", machineScope).Error(),
	}
}

func TestRustAnswersAsGo(t *testing.T) {
	rustvalues.Matches(t, "opencode.json", map[string]any{
		"names":       named(t),
		"requests":    requests(t),
		"messages":    readMessages(t),
		"extractions": extractions(),
		"launches":    launches(t),
		"follows":     follows(t),
		"deliveries":  deliveries(t),
		"one shots":   oneShots(t),
		"routes":      routes(t),
	})
}
