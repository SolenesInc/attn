package fakeclaudeapi

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/sdkparity"
)

// A Rule answers each conversation request, the main thread's or a subagent's, whose text since the
// last reply holds When.Prompt. The first rule that matches and has uses left answers; Times limits
// its uses, and zero means every match. Side requests (titles, suggestions, goal checks) never match.
type Rule struct {
	When  When  `json:"when"`
	Times int   `json:"times,omitempty"`
	Reply Reply `json:"reply"`
}

type When struct {
	Prompt string `json:"prompt"`
}

// A Reply is an HTTP error or a message: a thinking block, a text block and tool_use blocks, in that
// order. StopReason defaults to tool_use when the message calls a tool and end_turn otherwise.
// ContextTokens, when set, is the cached context the message's usage reports, in place of the model's.
type Reply struct {
	Thinking      string     `json:"thinking,omitempty"`
	Text          string     `json:"text,omitempty"`
	ToolUse       []ToolUse  `json:"tool_use,omitempty"`
	StopReason    string     `json:"stop_reason,omitempty"`
	ContextTokens int        `json:"context_tokens,omitempty"`
	Error         *HTTPError `json:"error,omitempty"`
	Hold          *Hold      `json:"hold,omitempty"`
}

type ToolUse struct {
	Name  string          `json:"name"`
	Input json.RawMessage `json:"input"`
}

type HTTPError struct {
	Status  int               `json:"status"`
	Headers map[string]string `json:"headers,omitempty"`
	Body    json.RawMessage   `json:"body"`
}

// A Hold stops the reply's stream after the event After names (message_start, message_delta, or
// content_block_start, content_block_delta or content_block_stop with ":<block index>") until
// Model.Release names it.
type Hold struct {
	Name  string `json:"name"`
	After string `json:"after"`
}

const ThinkingSignature = "attn-fake-thinking-signature"

var stopReasons = []string{"end_turn", "max_tokens", "stop_sequence", "tool_use", "pause_turn", "refusal"}

// ParseScript reads a scenario's model script: a JSON list of rules.
func ParseScript(data []byte) ([]Rule, error) {
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.DisallowUnknownFields()
	var rules []Rule
	if err := dec.Decode(&rules); err != nil {
		return nil, fmt.Errorf("model: %w", err)
	}
	if _, err := dec.Token(); !errors.Is(err, io.EOF) {
		return nil, errors.New("model: trailing data after the rules")
	}
	holds := map[string]bool{}
	for i, r := range rules {
		at := fmt.Sprintf("model[%d]", i)
		if err := r.check(at); err != nil {
			return nil, err
		}
		if h := r.Reply.Hold; h != nil {
			if holds[h.Name] {
				return nil, fmt.Errorf("%s.reply.hold.name: %q is already a hold; each hold has its own name", at, h.Name)
			}
			holds[h.Name] = true
		}
	}
	return rules, nil
}

// ScenarioScript reads sc's model script and checks that every release step names a hold it declares.
func ScenarioScript(sc sdkparity.Scenario) ([]Rule, error) {
	if len(sc.Model) == 0 {
		return nil, nil
	}
	rules, err := ParseScript(sc.Model)
	if err != nil {
		return nil, fmt.Errorf("%s: %w", sc.Name, err)
	}
	for qi, q := range sc.Queries {
		for si, s := range q.Steps {
			if s.Release != "" && !slices.ContainsFunc(rules, func(r Rule) bool { return r.Reply.Hold != nil && r.Reply.Hold.Name == s.Release }) {
				return nil, fmt.Errorf("%s: $.queries[%d].steps[%d].release: no model rule holds %q", sc.Name, qi, si, s.Release)
			}
		}
	}
	return rules, nil
}

func (r Rule) check(at string) error {
	if r.When.Prompt == "" {
		return fmt.Errorf("%s.when.prompt: a rule matches a phrase of the text since the last reply", at)
	}
	if r.Times < 0 {
		return fmt.Errorf("%s.times: times counts the requests the rule answers; leave it out for every match", at)
	}
	reply := r.Reply
	if reply.Error != nil {
		if reply.Thinking != "" || reply.Text != "" || len(reply.ToolUse) > 0 || reply.StopReason != "" || reply.ContextTokens != 0 || reply.Hold != nil {
			return fmt.Errorf("%s.reply: an error reply has only error", at)
		}
		if reply.Error.Status < 400 || reply.Error.Status > 599 {
			return fmt.Errorf("%s.reply.error.status: %d is not an HTTP error status", at, reply.Error.Status)
		}
		if !json.Valid(reply.Error.Body) {
			return fmt.Errorf("%s.reply.error.body: the body is the JSON the API answers with", at)
		}
		return nil
	}
	if reply.Thinking == "" && reply.Text == "" && len(reply.ToolUse) == 0 {
		return fmt.Errorf("%s.reply: a reply has thinking, text, tool_use or error", at)
	}
	for i, t := range reply.ToolUse {
		if t.Name == "" {
			return fmt.Errorf("%s.reply.tool_use[%d].name: a tool call names its tool", at, i)
		}
		var input map[string]any
		if json.Unmarshal(t.Input, &input) != nil || input == nil {
			return fmt.Errorf("%s.reply.tool_use[%d].input: a tool's input is a JSON object", at, i)
		}
	}
	if reply.ContextTokens != 0 && reply.ContextTokens <= cachedPrefixTokens {
		return fmt.Errorf("%s.reply.context_tokens: %d is not above the %d-token cached prefix every reported context holds", at, reply.ContextTokens, cachedPrefixTokens)
	}
	if reply.StopReason != "" && !slices.Contains(stopReasons, reply.StopReason) {
		return fmt.Errorf("%s.reply.stop_reason: %q is not one of %s", at, reply.StopReason, strings.Join(stopReasons, ", "))
	}
	if h := reply.Hold; h != nil {
		if h.Name == "" {
			return fmt.Errorf("%s.reply.hold.name: a hold has a name a release step uses", at)
		}
		if !slices.Contains(reply.points(), h.After) {
			return fmt.Errorf("%s.reply.hold.after: %q is not an event of this reply; its events are %s", at, h.After, strings.Join(reply.points(), ", "))
		}
	}
	return nil
}

func (r Reply) blocks() []map[string]any {
	var blocks []map[string]any
	if r.Thinking != "" {
		blocks = append(blocks, map[string]any{"type": "thinking", "thinking": r.Thinking, "signature": ThinkingSignature})
	}
	if r.Text != "" {
		blocks = append(blocks, map[string]any{"type": "text", "text": r.Text})
	}
	for _, t := range r.ToolUse {
		blocks = append(blocks, map[string]any{"type": "tool_use", "id": newID("toolu_"), "name": t.Name, "input": t.Input})
	}
	return blocks
}

func (r Reply) points() []string {
	points := []string{"message_start"}
	n := len(r.ToolUse)
	if r.Thinking != "" {
		n++
	}
	if r.Text != "" {
		n++
	}
	for i := range n {
		index := ":" + strconv.Itoa(i)
		points = append(points, "content_block_start"+index, "content_block_delta"+index, "content_block_stop"+index)
	}
	return append(points, "message_delta")
}

func (r Reply) stopReason() string {
	switch {
	case r.StopReason != "":
		return r.StopReason
	case len(r.ToolUse) > 0:
		return "tool_use"
	default:
		return "end_turn"
	}
}

type scriptedRule struct {
	Rule
	index int
	left  int
}

type hold struct {
	released chan struct{}
	release  func()
}

// Script makes rules answer the requests they match from now on, in place of the default replies.
func (m *Model) Script(rules []Rule) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.rules, m.holds = nil, map[string]*hold{}
	for i, r := range rules {
		m.rules = append(m.rules, &scriptedRule{Rule: r, index: i, left: r.Times})
		if r.Reply.Hold != nil {
			released := make(chan struct{})
			m.holds[r.Reply.Hold.Name] = &hold{released: released, release: sync.OnceFunc(func() { close(released) })}
		}
	}
}

// Release lets every stream the named hold stops, and every later one, run on.
func (m *Model) Release(name string) error {
	m.mu.Lock()
	h, ok := m.holds[name]
	m.mu.Unlock()
	if !ok {
		return fmt.Errorf("no rule holds %q", name)
	}
	h.release()
	return nil
}

func (m *Model) match(prompt string) *scriptedRule {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, r := range m.rules {
		if r.Times > 0 && r.left == 0 {
			continue
		}
		if strings.Contains(prompt, r.When.Prompt) {
			if r.Times > 0 {
				r.left--
			}
			return r
		}
	}
	return nil
}

func (m *Model) reply(w http.ResponseWriter, r *http.Request, rule *scriptedRule, model string, stream bool) {
	reply := rule.Reply
	if e := reply.Error; e != nil {
		for k, v := range e.Headers {
			w.Header().Set(k, v)
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(e.Status)
		_, _ = w.Write(e.Body)
		return
	}
	usage := m.usage()
	if reply.ContextTokens != 0 {
		usage = m.contextUsageFor(reply.ContextTokens)
	}
	blocks := reply.blocks()
	if !stream {
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]any{
			"id": messageID(), "type": "message", "role": "assistant", "model": model, "content": blocks,
			"stop_reason": reply.stopReason(), "stop_sequence": nil, "usage": usage,
		})
		return
	}
	var held *hold
	if reply.Hold != nil {
		m.mu.Lock()
		held = m.holds[reply.Hold.Name]
		m.mu.Unlock()
	}
	w.Header().Set("Content-Type", "text/event-stream")
	w.Header().Set("Cache-Control", "no-cache")
	flusher, _ := w.(http.Flusher)
	send := func(point, event string, payload map[string]any) bool {
		payload["type"] = event
		encoded, _ := json.Marshal(payload)
		_, _ = fmt.Fprintf(w, "event: %s\ndata: %s\n\n", event, encoded)
		if held == nil || reply.Hold.After != point {
			return true
		}
		if flusher != nil {
			flusher.Flush()
		}
		select {
		case <-held.released:
			return true
		case <-r.Context().Done():
			return false
		}
	}
	if !send("message_start", "message_start", map[string]any{"message": map[string]any{
		"id": messageID(), "type": "message", "role": "assistant", "model": model, "content": []any{},
		"stop_reason": nil, "stop_sequence": nil, "usage": usage,
	}}) {
		return
	}
	for i, block := range blocks {
		index := ":" + strconv.Itoa(i)
		var start map[string]any
		var deltas []map[string]any
		switch block["type"] {
		case "thinking":
			start = map[string]any{"type": "thinking", "thinking": "", "signature": ""}
			deltas = []map[string]any{
				{"type": "thinking_delta", "thinking": block["thinking"]},
				{"type": "signature_delta", "signature": ThinkingSignature},
			}
		case "text":
			start = map[string]any{"type": "text", "text": ""}
			deltas = []map[string]any{{"type": "text_delta", "text": block["text"]}}
		case "tool_use":
			start = map[string]any{"type": "tool_use", "id": block["id"], "name": block["name"], "input": map[string]any{}}
			deltas = []map[string]any{{"type": "input_json_delta", "partial_json": string(block["input"].(json.RawMessage))}}
		}
		if !send("content_block_start"+index, "content_block_start", map[string]any{"index": i, "content_block": start}) {
			return
		}
		for _, delta := range deltas {
			if !send("content_block_delta"+index, "content_block_delta", map[string]any{"index": i, "delta": delta}) {
				return
			}
		}
		if !send("content_block_stop"+index, "content_block_stop", map[string]any{"index": i}) {
			return
		}
	}
	if !send("message_delta", "message_delta", map[string]any{"delta": map[string]any{"stop_reason": reply.stopReason(), "stop_sequence": nil}, "usage": map[string]int{"output_tokens": 2}}) {
		return
	}
	send("message_stop", "message_stop", map[string]any{})
}
