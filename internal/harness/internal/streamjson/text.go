package streamjson

import (
	"encoding/json"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
)

type stream struct {
	Message string       `json:"message,omitzero"`
	Entry   string       `json:"entry,omitzero"`
	Kind    chatlog.Kind `json:"kind,omitzero"`
	Added   bool         `json:"added,omitzero"`
}

type streamEvent struct {
	Type    string `json:"type"`
	Message struct {
		ID    string `json:"id"`
		Usage tokens `json:"usage"`
	} `json:"message"`
	ContentBlock block `json:"content_block"`
	Delta        struct {
		Type     string `json:"type"`
		Text     string `json:"text"`
		Thinking string `json:"thinking"`
	} `json:"delta"`
	Usage tokenDelta `json:"usage"`
}

type block struct {
	Type     string          `json:"type"`
	ID       string          `json:"id"`
	Name     string          `json:"name"`
	Text     string          `json:"text"`
	Thinking string          `json:"thinking"`
	Input    json.RawMessage `json:"input"`
}

func (b block) said() (chatlog.Kind, string, bool) {
	switch b.Type {
	case "text":
		return chatlog.KindAssistant, b.Text, true
	case "thinking":
		return chatlog.KindReasoning, b.Thinking, true
	}
	return "", "", false
}

func said(kind chatlog.Kind, text string, at int64) chatlog.Data {
	if kind == chatlog.KindReasoning {
		return chatlog.Reasoning{Text: text, At: at}
	}
	return chatlog.Assistant{Text: text, At: at}
}

func (fx *effects) streamed(p claudesdk.PartialAssistant) {
	var ev streamEvent
	if p.ParentToolUseID != nil || json.Unmarshal(p.Event, &ev) != nil {
		return
	}
	switch ev.Type {
	case "message_start":
		u := ev.Message.Usage
		u.At = fx.m.nowMS()
		fx.s.Stream, fx.s.Tokens, fx.dirty = stream{Message: ev.Message.ID}, u, true
	case "message_delta":
		fx.s.Tokens, fx.dirty = ev.Usage.onto(fx.s.Tokens), true
	case "content_block_start":
		if kind, _, ok := ev.ContentBlock.said(); ok {
			fx.s.Stream.Entry, fx.s.Stream.Kind, fx.s.Stream.Added, fx.dirty = fx.lineID("m"), kind, false, true
		}
		if ev.ContentBlock.Type == "tool_use" {
			fx.callStarted(ev.ContentBlock.ID, ev.ContentBlock.Name)
		}
	case "content_block_delta":
		switch ev.Delta.Type {
		case "text_delta":
			fx.say(chatlog.KindAssistant, ev.Delta.Text)
		case "thinking_delta":
			fx.say(chatlog.KindReasoning, ev.Delta.Thinking)
		}
	}
}

func (fx *effects) say(kind chatlog.Kind, text string) {
	open := &fx.s.Stream
	if text == "" || open.Entry == "" || open.Kind != kind {
		return
	}
	if open.Added {
		fx.st.Change(chatlog.Append{ID: open.Entry, Text: text})
		return
	}
	fx.st.Change(chatlog.Add{ID: open.Entry, Data: said(kind, text, fx.at())})
	open.Added, fx.dirty = true, true
}

func (fx *effects) assistant(a claudesdk.Assistant) {
	var m struct {
		ID      string  `json:"id"`
		Content []block `json:"content"`
	}
	if a.Error != "" || json.Unmarshal(a.Message, &m) != nil {
		return
	}
	if a.ParentToolUseID != nil {
		fx.subagentCalls(*a.ParentToolUseID, m.Content)
		return
	}
	for i, b := range m.Content {
		if b.Type == "tool_use" {
			fx.callInput(b.ID, b.Name, b.Input, "")
			continue
		}
		kind, text, ok := b.said()
		if !ok || text == "" {
			continue
		}
		if open := &fx.s.Stream; open.Message == m.ID && open.Kind == kind && open.Entry != "" {
			if !open.Added {
				fx.st.Change(chatlog.Add{ID: open.Entry, Data: said(kind, text, fx.at())})
				open.Added, fx.dirty = true, true
			}
			continue
		}
		fx.st.Change(chatlog.Add{ID: fx.lineID("m") + "/" + strconv.Itoa(i), Data: said(kind, text, fx.at())})
	}
}

func (fx *effects) subagentCalls(parent string, content []block) {
	for _, b := range content {
		if b.Type == "tool_use" {
			fx.callInput(b.ID, b.Name, b.Input, fx.parentOf(parent))
		}
	}
}

var commandOutputTags = []string{"local-command-stdout", "local-command-stderr"}

func (fx *effects) replayed(u claudesdk.User) {
	var m struct {
		Content json.RawMessage `json:"content"`
	}
	var text string
	if !u.IsReplay || u.ParentToolUseID != nil || compacted(u.Raw) || json.Unmarshal(u.Message, &m) != nil || json.Unmarshal(m.Content, &text) != nil {
		return
	}
	if out, ok := commandOutput(text); ok {
		fx.answer(out)
	}
}

func (fx *effects) localCommand(out claudesdk.LocalCommandOutput) {
	if text, ok := commandOutput(out.Content); ok {
		fx.answer(text)
		return
	}
	fx.answer(strings.TrimSpace(out.Content))
}

func commandOutput(text string) (string, bool) {
	var parts []string
	for _, tag := range commandOutputTags {
		_, rest, found := strings.Cut(text, "<"+tag+">")
		if !found {
			continue
		}
		inner, _, _ := strings.Cut(rest, "</"+tag+">")
		if inner = strings.TrimSpace(inner); inner != "" {
			parts = append(parts, inner)
		}
	}
	return strings.Join(parts, "\n"), len(parts) > 0
}

func (fx *effects) answer(text string) {
	if text != "" {
		fx.st.Change(chatlog.Add{ID: fx.lineID("m"), Data: chatlog.Assistant{Text: text, At: fx.at()}})
	}
}

func (fx *effects) lineID(prefix string) string {
	return prefix + "/" + fx.m.agent.ID + "/" + strconv.FormatInt(fx.got.End, 10)
}
