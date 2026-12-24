package transcripts

import (
	"bytes"
	"encoding/json"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/claudesdk"
)

type fields claudesdk.Record[json.RawMessage]

// last is the value JSON.parse keeps for a key: of two equal keys, the later one.
func (f fields) last(key string) (json.RawMessage, bool) {
	for _, m := range slices.Backward(f) {
		if m.Key == key {
			return m.Value, true
		}
	}
	return nil, false
}

func (f fields) set(key string, value json.RawMessage) fields {
	for i := range f {
		if f[i].Key == key {
			f[i].Value = value
			return f
		}
	}
	return append(f, claudesdk.Field[json.RawMessage]{Key: key, Value: value})
}

func (f fields) text() string {
	var b strings.Builder
	b.WriteByte('{')
	for i, m := range f {
		if i > 0 {
			b.WriteByte(',')
		}
		b.WriteString(quote(m.Key))
		b.WriteByte(':')
		b.Write(m.Value)
	}
	b.WriteByte('}')
	return b.String()
}

func quote(s string) string {
	data, err := json.Marshal(s)
	if err != nil {
		panic(err)
	}
	return claudesdk.JSONStringify(data)
}

func readFields(raw []byte) (fields, bool) {
	var r claudesdk.Record[json.RawMessage]
	if err := json.Unmarshal(raw, &r); err != nil {
		return nil, false
	}
	return fields(r), true
}

// entry is one line of a transcript. A line that is no JSON object has no kind.
type entry struct {
	text   []byte
	fields fields
	object bool
	kind   string
}

func readEntry(text []byte) entry {
	e := entry{text: text}
	e.fields, e.object = readFields(bytes.TrimLeft(text, "\x00"))
	e.kind, _ = e.str("type")
	return e
}

func (e entry) str(key string) (string, bool) { return e.fields.str(key) }

func (f fields) str(key string) (string, bool) {
	raw, _ := f.last(key)
	var s *string
	if json.Unmarshal(raw, &s) != nil || s == nil {
		return "", false
	}
	return *s, true
}

func (f fields) finite(key string) (float64, bool) {
	raw, _ := f.last(key)
	var n *float64
	if json.Unmarshal(raw, &n) != nil || n == nil {
		return 0, false
	}
	return *n, true
}

// number is 0 for a field that holds no finite number.
func (f fields) number(key string) float64 {
	n, _ := f.finite(key)
	return n
}

// is reports whether a field holds what JavaScript takes for true.
func (e entry) is(key string) bool {
	raw, _ := e.fields.last(key)
	return truthy(raw)
}

func (e entry) parent() claudesdk.Null[string] {
	raw, ok := e.fields.last("parentUuid")
	if ok && string(raw) == "null" {
		return claudesdk.Nil[string]()
	}
	if parent, ok := e.str("parentUuid"); ok {
		return claudesdk.Some(parent)
	}
	return claudesdk.Null[string]{}
}

// root reports whether the line starts a conversation. One after a compaction goes on with the one before it.
func (e entry) root() bool {
	subtype, _ := e.str("subtype")
	return e.kind != "progress" && bytes.Contains(e.text, []byte(`"parentUuid":null`)) && e.parent().IsNull() && subtype != "compact_boundary" && !e.is("isSidechain")
}

// canonical is the line as JSON.stringify writes it, field by field.
func (e entry) canonical() fields {
	f, _ := readFields([]byte(claudesdk.JSONStringify(bytes.TrimLeft(e.text, "\x00"))))
	return f
}

// stateLine is a line whose state a resumed session looks up by its own session id.
type stateLine struct {
	fields   fields
	seen     int
	afterCut bool
}

// holds is the state, whatever session wrote it.
func (s stateLine) holds() string {
	return slices.DeleteFunc(slices.Clone(s.fields), func(m claudesdk.Field[json.RawMessage]) bool { return m.Key == "sessionId" }).text()
}

func (e entry) state() (stateLine, bool) {
	_, named := e.str("sessionId")
	tools, _ := e.fields.last("tools")
	replacements, _ := e.fields.last("replacements")
	atis, latched := e.str("atis")
	switch e.kind {
	case "tools-used":
		return stateLine{fields: e.canonical()}, named && isArray(tools)
	case "content-replacement":
		return stateLine{fields: e.canonical()}, named && isArray(replacements)
	case "atis-latch":
		return stateLine{fields: e.canonical()}, named && latched && !strings.ContainsFunc(atis, notVisibleASCII)
	case "api-request-route":
		return stateLine{fields: e.canonical()}, true
	}
	return stateLine{}, false
}

func notVisibleASCII(r rune) bool { return r <= ' ' || r > '~' }

func isArray(raw json.RawMessage) bool { return len(raw) > 0 && raw[0] == '[' }

func (s stateLine) session() string {
	session, _ := s.fields.last("sessionId")
	return string(session)
}

func (s stateLine) of(session string) string {
	return slices.Clone(s.fields).set("sessionId", json.RawMessage(session)).text()
}

// truthy is JavaScript's reading of a value as a condition; a missing one is false.
func truthy(raw json.RawMessage) bool {
	switch claudesdk.JSONStringify(raw) {
	case "", "null", "false", "0", `""`:
		return false
	}
	return true
}
