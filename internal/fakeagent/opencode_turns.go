package fakeagent

import (
	"encoding/base64"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
)

// A turn of the fake OpenCode server follows the last line of the input that started it:
//
//	say <text>        answers text
//	hold              answers once the test releases it (the TUI's release), unless interrupted
//	ask <command>     runs command as the rules say: allowed, denied, or asked and then answered with the reply
//	asks <a>|<b>      the same for several commands, asking for all that need it at once
//	mcp <tool> [json] calls tool of the attn MCP server in the server's config, naming the conversation in _meta
//	run <command>     runs command in a shell whose OPENCODE_SESSION_ID names the conversation
//	child <step>      runs step in a new subagent conversation and answers what it answered
//	again <step>      runs step in the conversation's existing subagent, as the subagent tool continues one
//	question          asks a question form and waits for the answer
//	edit <path>       writes path with its write tool
//	fail              fails as a provider refusing the key
//
// Rules come from the permissions and policies of opencode.json in the conversation's folder, then the conversation's
// own permissions, and the last rule that matches decides, as OpenCode reads them. A command no rule names is asked.
//
// Anything else answers "ok: <text>". Each step spends 100 input and 10 output tokens and $0.01.
const (
	openCodeStepInput  = 100
	openCodeStepOutput = 10
	openCodeStepCost   = 0.01
)

type openCodeTokens struct {
	Input     int64 `json:"input"`
	Output    int64 `json:"output"`
	Reasoning int64 `json:"reasoning"`
	Cache     struct {
		Read  int64 `json:"read"`
		Write int64 `json:"write"`
	} `json:"cache"`
}

type openCodeLive struct {
	subscribers map[chan []byte]struct{}
	running     map[string]*openCodeRun
	queued      map[string][]OpenCodeMessage
	asks        []*openCodeAsk
	held        []chan struct{}
	clock       int64
	ids         int
}

type openCodeRun struct {
	stop    chan struct{}
	stopped bool
	steer   []OpenCodeMessage
}

type openCodeAsk struct {
	ID        string          `json:"id"`
	SessionID string          `json:"sessionID"`
	Action    string          `json:"action,omitempty"`
	Resources []string        `json:"resources,omitempty"`
	Metadata  map[string]bool `json:"metadata,omitempty"`
	Title     string          `json:"title,omitempty"`
	form      bool
	answered  chan string
}

func newOpenCodeLive() openCodeLive {
	return openCodeLive{subscribers: map[chan []byte]struct{}{}, running: map[string]*openCodeRun{}, queued: map[string][]OpenCodeMessage{}}
}

// now is a time that orders the server's records: later than every one before it.
func (l *openCodeLive) now() int64 {
	l.clock = max(l.clock+1, time.Now().UnixMilli())
	return l.clock
}

func (l *openCodeLive) id(prefix string) string {
	l.ids++
	return fmt.Sprintf("%s_fake%d%d", prefix, time.Now().UnixNano(), l.ids)
}

func (s *openCodeServer) publish(kind string, data any) {
	_ = s.save()
	frame, _ := json.Marshal(map[string]any{"type": kind, "data": data})
	for sub := range s.live.subscribers {
		select {
		case sub <- frame:
		default:
		}
	}
}

func (s *openCodeServer) events(w http.ResponseWriter, req *http.Request) {
	flusher, ok := w.(http.Flusher)
	if !ok {
		http.Error(w, "no streaming", http.StatusInternalServerError)
		return
	}
	sub := make(chan []byte, 4096)
	s.mu.Lock()
	s.live.subscribers[sub] = struct{}{}
	s.mu.Unlock()
	defer func() {
		s.mu.Lock()
		delete(s.live.subscribers, sub)
		s.mu.Unlock()
	}()
	w.Header().Set("Content-Type", "text/event-stream")
	fmt.Fprint(w, "data: {\"type\":\"server.connected\",\"data\":{}}\n\n")
	flusher.Flush()
	for {
		select {
		case <-req.Context().Done():
			return
		case frame := <-sub:
			fmt.Fprintf(w, "data: %s\n\n", frame)
			flusher.Flush()
		}
	}
}

func (s *openCodeServer) holds(session *OpenCodeSession, id string) bool {
	has := func(m OpenCodeMessage) bool { return m.ID == id }
	if slices.ContainsFunc(session.Messages, has) || slices.ContainsFunc(s.live.queued[session.ID], has) {
		return true
	}
	run := s.live.running[session.ID]
	return run != nil && slices.ContainsFunc(run.steer, has)
}

// take accepts input m into conversation id: it joins a running turn unless delivered to queue, and otherwise starts one.
func (s *openCodeServer) take(id string, m OpenCodeMessage, delivery string) {
	if delivery == "" {
		delivery = "steer"
	}
	s.publish("session.inbox.enqueued", map[string]any{"sessionID": id, "inboxID": m.ID, "item": map[string]any{"type": m.Type, "payload": map[string]string{"text": m.Text}, "delivery": delivery}})
	run := s.live.running[id]
	switch {
	case run == nil:
		s.start(id, []OpenCodeMessage{m})
	case delivery == "queue":
		s.live.queued[id] = append(s.live.queued[id], m)
	default:
		run.steer = append(run.steer, m)
	}
}

func (s *openCodeServer) start(id string, items []OpenCodeMessage) {
	run := &openCodeRun{stop: make(chan struct{})}
	s.live.running[id] = run
	s.publish("session.execution.started", map[string]string{"sessionID": id})
	go s.run(id, run, items)
}

func (s *openCodeServer) run(id string, run *openCodeRun, items []OpenCodeMessage) {
	s.mu.Lock()
	defer s.mu.Unlock()
	outcome, failure := "succeeded", json.RawMessage(nil)
	for len(items) > 0 && outcome == "succeeded" {
		session := s.db.Sessions[id]
		for _, m := range items {
			m.Created = s.live.now()
			session.Messages = append(session.Messages, m)
			s.publish("session.inbox.delivered", map[string]string{"sessionID": id, "inboxID": m.ID})
		}
		last := items[len(items)-1].Text
		if session.Title == "" && session.ParentID == "" {
			session.Title = "fake title: " + last
			s.publish("session.renamed", map[string]string{"sessionID": id, "title": session.Title})
		}
		lines := strings.Split(strings.TrimSpace(last), "\n")
		outcome, failure = s.step(id, run, strings.TrimSpace(lines[len(lines)-1]))
		items, run.steer = run.steer, nil
	}
	if outcome != "succeeded" {
		s.live.queued[id] = append(items, s.live.queued[id]...)
	}
	session := s.db.Sessions[id]
	session.Messages = append(session.Messages, OpenCodeMessage{ID: s.live.id("msg"), Type: "idle", Outcome: outcome, Error: failure, Created: s.live.now()})
	switch outcome {
	case "succeeded":
		s.publish("session.execution.succeeded", map[string]string{"sessionID": id})
	case "failed":
		s.publish("session.execution.failed", map[string]any{"sessionID": id, "error": failure})
	default:
		s.publish("session.execution.interrupted", map[string]string{"sessionID": id, "reason": "user"})
	}
	delete(s.live.running, id)
	_ = s.save()
	if next := s.live.queued[id]; len(next) > 0 && outcome == "succeeded" {
		s.live.queued[id] = next[1:]
		s.start(id, next[:1])
	}
}

// step runs one step of conversation id for input text, with the server's lock held except while it waits.
func (s *openCodeServer) step(id string, run *openCodeRun, text string) (string, json.RawMessage) {
	verb, arg, _ := strings.Cut(text, " ")
	reply := "ok: " + text
	switch verb {
	case "say":
		reply = arg
	case "hold":
		release := make(chan struct{})
		s.live.held = append(s.live.held, release)
		partial := OpenCodeMessage{ID: s.live.id("msg"), Type: "assistant", Text: "half a reply", Writing: true, Created: s.live.now()}
		s.db.Sessions[id].Messages = append(s.db.Sessions[id].Messages, partial)
		released := s.wait(run, release)
		s.db.Sessions[id].Messages = slices.DeleteFunc(s.db.Sessions[id].Messages, func(m OpenCodeMessage) bool { return m.ID == partial.ID })
		if !released {
			return s.interrupted(id)
		}
		reply = "held"
	case "ask", "asks":
		var settled []string
		var asks []*openCodeAsk
		for _, command := range strings.Split(arg, "|") {
			command = strings.TrimSpace(command)
			switch effect, required := s.permission(id, "shell", command); effect {
			case "allow":
				settled = append(settled, "allowed")
			case "deny":
				settled = append(settled, "denied")
			default:
				ask := &openCodeAsk{ID: s.live.id("per"), SessionID: id, Action: "shell", Resources: []string{command}}
				if required {
					ask.Metadata = map[string]bool{"required": true}
				}
				asks = append(asks, ask)
			}
		}
		answers, ok := s.askAll(run, asks)
		if !ok {
			return s.interrupted(id)
		}
		reply = strings.Join(append(settled, answers...), ", ") + ": " + arg
	case "child":
		child := s.live.id("ses")
		s.db.Sessions[child] = &OpenCodeSession{ID: child, ParentID: id, Location: s.db.Sessions[id].Location, Model: s.db.Sessions[id].Model, Permissions: s.db.Sessions[id].Permissions, Metadata: map[string]string{}}
		s.publish("session.created", map[string]string{"sessionID": child, "parentID": id})
		s.publish("session.execution.started", map[string]string{"sessionID": child})
		outcome, failure := s.step(child, run, arg)
		if outcome != "succeeded" {
			return outcome, failure
		}
		s.publish("session.execution.succeeded", map[string]string{"sessionID": child})
		said := s.db.Sessions[child].Messages
		reply = said[len(said)-1].Text
	case "again":
		var child string
		for _, session := range s.db.Sessions {
			if session.ParentID == id {
				child = session.ID
			}
		}
		if child == "" {
			return "failed", json.RawMessage(`{"message":"no subagent to continue"}`)
		}
		s.publish("session.execution.started", map[string]string{"sessionID": child})
		outcome, failure := s.step(child, run, arg)
		if outcome != "succeeded" {
			return outcome, failure
		}
		s.publish("session.execution.succeeded", map[string]string{"sessionID": child})
		said := s.db.Sessions[child].Messages
		reply = said[len(said)-1].Text
	case "mcp":
		tool, arguments, _ := strings.Cut(arg, " ")
		reply = s.unlocked(func() string { return s.callTool(id, tool, arguments) })
	case "run":
		reply = s.unlocked(func() string {
			cmd := exec.Command("/bin/sh", "-c", arg)
			cmd.Env = append(os.Environ(), "OPENCODE_SESSION_ID="+id)
			out, err := cmd.CombinedOutput()
			if err != nil {
				return fmt.Sprintf("%v: %s", err, out)
			}
			return strings.TrimSpace(string(out))
		})
	case "question":
		answer, ok := s.ask(run, &openCodeAsk{ID: s.live.id("frm"), SessionID: id, Title: "Which one?", form: true})
		if !ok {
			return s.interrupted(id)
		}
		reply = "answered " + answer
	case "edit":
		call := s.live.id("call")
		s.publish("session.tool.input.started", map[string]string{"sessionID": id, "id": call, "name": "write"})
		s.publish("session.tool.called", map[string]any{"sessionID": id, "id": call, "input": map[string]string{"path": arg, "content": "edited"}})
		s.publish("session.tool.success", map[string]any{"sessionID": id, "id": call, "content": []any{}})
		reply = "edited " + arg
	case "fail":
		failure := json.RawMessage(`{"type":"provider.auth","message":"Unauthorized","status":401}`)
		s.publish("session.step.failed", map[string]any{"sessionID": id, "error": failure})
		return "failed", failure
	}
	s.spend(id)
	assistant := s.live.id("msg")
	s.db.Sessions[id].Messages = append(s.db.Sessions[id].Messages, OpenCodeMessage{ID: assistant, Type: "assistant", Text: reply, Created: s.live.now()})
	s.publish("session.text.ended", map[string]any{"sessionID": id, "assistantMessageID": assistant, "ordinal": 0, "text": reply})
	return "succeeded", nil
}

type openCodeRule struct{ Action, Resource, Effect string }

func (r openCodeRule) matches(action, resource string) bool {
	pattern := "^" + strings.ReplaceAll(regexp.QuoteMeta(r.Resource), `\*`, ".*") + "$"
	return (r.Action == "*" || r.Action == action) && regexp.MustCompile(pattern).MatchString(resource)
}

// permission is what OpenCode does when conversation id wants action on resource, and whether its policy requires a
// person to answer the request.
func (s *openCodeServer) permission(id, action, resource string) (effect string, required bool) {
	var config struct{ Permissions, Policies []openCodeRule }
	if data, err := os.ReadFile(filepath.Join(s.db.Sessions[id].Location.Directory, "opencode.json")); err == nil {
		_ = json.Unmarshal(data, &config)
	}
	var session []openCodeRule
	_ = json.Unmarshal(s.db.Sessions[id].Permissions, &session)
	effect = "ask"
	for _, rule := range append(config.Permissions, session...) {
		if rule.matches(action, resource) {
			effect = rule.Effect
		}
	}
	for _, policy := range config.Policies {
		if effect != "deny" && policy.Action == "experimental.tool.auto" && policy.Effect == "deny" &&
			(openCodeRule{Action: "*", Resource: policy.Resource}).matches(action, action+":"+resource) {
			return "ask", true
		}
	}
	return effect, false
}

func (s *openCodeServer) unlocked(do func() string) string {
	s.mu.Unlock()
	defer s.mu.Lock()
	return do()
}

func (s *openCodeServer) callTool(id, tool, arguments string) string {
	var config struct {
		MCP struct {
			Servers map[string]struct {
				URL     string            `json:"url"`
				Headers map[string]string `json:"headers"`
			} `json:"servers"`
		} `json:"mcp"`
	}
	_ = json.Unmarshal([]byte(os.Getenv("OPENCODE_CONFIG_CONTENT")), &config)
	attn, ok := config.MCP.Servers["attn"]
	if !ok {
		return "error: no attn MCP server in the config"
	}
	args := map[string]any{}
	if arguments != "" {
		if err := json.Unmarshal([]byte(arguments), &args); err != nil {
			return "error: " + err.Error()
		}
	}
	result, err := callMCPTool(httpMCPServer{url: attn.URL, authorization: attn.Headers["Authorization"]}, tool, args, map[string]any{"ai.opencode/sessionID": id})
	if err != nil {
		return "error: " + err.Error()
	}
	if result.IsError {
		return "tool error: " + result.Text
	}
	return result.Text
}

func (s *openCodeServer) spend(id string) {
	session := s.db.Sessions[id]
	session.Tokens.Input += openCodeStepInput
	session.Tokens.Output += openCodeStepOutput
	session.Cost += openCodeStepCost
	s.publish("session.step.ended", map[string]any{"sessionID": id, "finish": "stop", "cost": openCodeStepCost, "tokens": map[string]int{"input": openCodeStepInput, "output": openCodeStepOutput}})
}

func (s *openCodeServer) interrupted(id string) (string, json.RawMessage) {
	s.publish("session.step.failed", map[string]any{"sessionID": id, "error": map[string]string{"type": "aborted", "message": "Step interrupted"}})
	return "interrupted", nil
}

// wait waits for release with the lock released, and reports false when the turn was interrupted.
func (s *openCodeServer) wait(run *openCodeRun, release chan struct{}) bool {
	s.mu.Unlock()
	defer s.mu.Lock()
	select {
	case <-run.stop:
		return false
	case <-release:
		return true
	}
}

func (s *openCodeServer) ask(run *openCodeRun, a *openCodeAsk) (string, bool) {
	answers, ok := s.askAll(run, []*openCodeAsk{a})
	if !ok {
		return "", false
	}
	return answers[0], true
}

// askAll asks every one of asks at once and waits until each has its reply, which reply publishes as it comes.
func (s *openCodeServer) askAll(run *openCodeRun, asks []*openCodeAsk) ([]string, bool) {
	for _, a := range asks {
		a.answered = make(chan string, 1)
		s.live.asks = append(s.live.asks, a)
		if a.form {
			s.publish("form.created", map[string]any{"form": a})
		} else {
			s.publish("permission.asked", a)
			s.signal(openCodeAskingPipe)
		}
	}
	s.mu.Unlock()
	answers := make([]string, 0, len(asks))
	stopped := false
	for _, a := range asks {
		select {
		case answer := <-a.answered:
			answers = append(answers, answer)
		case <-run.stop:
			stopped = true
		}
		if stopped {
			break
		}
	}
	s.mu.Lock()
	s.live.asks = slices.DeleteFunc(s.live.asks, func(x *openCodeAsk) bool { return slices.Contains(asks, x) })
	return answers, !stopped
}

// reply answers ask a once and publishes its reply.
func (s *openCodeServer) reply(a *openCodeAsk, answer string) {
	s.live.asks = slices.DeleteFunc(s.live.asks, func(x *openCodeAsk) bool { return x == a })
	a.answered <- answer
	if a.form {
		s.publish("form.replied", map[string]any{"id": a.ID, "sessionID": a.SessionID, "answer": map[string]string{"choice": answer}})
	} else {
		s.publish("permission.replied", map[string]string{"sessionID": a.SessionID, "requestID": a.ID, "reply": answer})
	}
}

func (s *openCodeServer) serveTurns(w http.ResponseWriter, req *http.Request, path string, parts []string) {
	switch {
	case req.Method == http.MethodGet && path == "session/active":
		active := map[string]any{}
		for id := range s.live.running {
			active[id] = map[string]string{"type": "running"}
		}
		writeData(w, active)
	case req.Method == http.MethodPost && path == "fake/release":
		for _, release := range s.live.held {
			close(release)
		}
		s.live.held = nil
		w.WriteHeader(http.StatusNoContent)
	case req.Method == http.MethodPost && path == "fake/answer":
		var in struct{ Decision string }
		_ = json.NewDecoder(req.Body).Decode(&in)
		if len(s.live.asks) == 0 {
			http.Error(w, "nothing asked", http.StatusConflict)
			return
		}
		answer := map[string]string{"approve": "once", "reject": "reject", "answer": "first"}[in.Decision]
		s.reply(s.live.asks[0], answer)
		w.WriteHeader(http.StatusNoContent)
	case len(parts) < 3 || parts[0] != "session" || s.db.Sessions[parts[1]] == nil:
		http.NotFound(w, req)
	case req.Method == http.MethodGet && (parts[2] == "permission" || parts[2] == "form"):
		list := []*openCodeAsk{}
		for _, a := range s.live.asks {
			if a.SessionID == parts[1] && a.form == (parts[2] == "form") {
				list = append(list, a)
			}
		}
		writeData(w, list)
	case req.Method == http.MethodPost && len(parts) == 5 && (parts[2] == "permission" || parts[2] == "form") && parts[4] == "reply":
		for _, a := range s.live.asks {
			if a.ID == parts[3] && a.SessionID == parts[1] {
				var in struct {
					Decision string         `json:"decision"`
					Answer   map[string]any `json:"answer"`
				}
				_ = json.NewDecoder(req.Body).Decode(&in)
				s.reply(a, in.Decision)
				w.WriteHeader(http.StatusNoContent)
				return
			}
		}
		http.NotFound(w, req)
	case req.Method == http.MethodGet && parts[2] == "inbox":
		items := []map[string]string{}
		for _, m := range s.live.queued[parts[1]] {
			items = append(items, map[string]string{"id": m.ID})
		}
		if run := s.live.running[parts[1]]; run != nil {
			for _, m := range run.steer {
				items = append(items, map[string]string{"id": m.ID})
			}
		}
		writeData(w, items)
	case req.Method == http.MethodGet && parts[2] == "message":
		s.messages(w, req, s.db.Sessions[parts[1]])
	case req.Method == http.MethodPost && parts[2] == "interrupt":
		run := s.live.running[parts[1]]
		if run != nil && !run.stopped {
			run.stopped = true
			close(run.stop)
		}
		_ = json.NewEncoder(w).Encode(map[string]bool{"interrupted": run != nil})
	case req.Method == http.MethodPost && parts[2] == "compact":
		var in struct{ ID string }
		_ = json.NewDecoder(req.Body).Decode(&in)
		session := s.db.Sessions[parts[1]]
		if !s.holds(session, in.ID) {
			s.publish("session.compaction.started", map[string]string{"sessionID": session.ID, "reason": "manual", "inputID": in.ID})
			session.Messages = append(session.Messages, OpenCodeMessage{ID: in.ID, Type: "compaction", Created: s.live.now()})
			s.publish("session.compaction.ended", map[string]string{"sessionID": session.ID, "reason": "manual", "text": "summary"})
			_ = s.save()
		}
		writeData(w, map[string]string{"id": in.ID})
	default:
		http.NotFound(w, req)
	}
}

func (s *openCodeServer) messages(w http.ResponseWriter, req *http.Request, session *OpenCodeSession) {
	q := req.URL.Query()
	limit, _ := strconv.Atoi(q.Get("limit"))
	at := openCodeCursor{Order: q.Get("order")}
	if raw := q.Get("cursor"); raw != "" {
		decoded, err := base64.RawURLEncoding.DecodeString(raw)
		if err != nil || json.Unmarshal(decoded, &at) != nil {
			http.Error(w, "bad cursor", http.StatusBadRequest)
			return
		}
	}
	var list []map[string]any
	for _, m := range session.Messages {
		kind := m.Type
		if kind == "" {
			kind = map[bool]string{true: "synthetic", false: "user"}[m.Synthetic]
		}
		if want := q.Get("type"); want != "" && want != kind {
			continue
		}
		entry := map[string]any{"id": m.ID, "type": kind, "time": map[string]int64{"created": m.Created}}
		switch kind {
		case "assistant":
			entry["content"] = []any{map[string]string{"type": "text", "text": m.Text}}
			if !m.Writing {
				entry["time"] = map[string]int64{"created": m.Created, "completed": m.Created}
			}
		case "idle":
			entry["outcome"] = m.Outcome
			if len(m.Error) > 0 {
				entry["error"] = m.Error
			}
		default:
			entry["text"] = m.Text
		}
		list = append(list, entry)
	}
	if at.Order == "desc" {
		slices.Reverse(list)
	}
	list = list[min(at.After, len(list)):]
	if limit > 0 && len(list) > limit {
		list = list[:limit]
	}
	if list == nil {
		list = []map[string]any{}
	}
	next, _ := json.Marshal(openCodeCursor{Order: at.Order, After: at.After + len(list)})
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(map[string]any{"data": list, "cursor": map[string]string{"next": base64.RawURLEncoding.EncodeToString(next)}})
}

type openCodeCursor struct {
	Order string `json:"order"`
	After int    `json:"after"`
}
