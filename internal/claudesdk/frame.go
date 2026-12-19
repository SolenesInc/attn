package claudesdk

import (
	"bytes"
	"encoding/json"
	"unicode/utf8"
)

// Message is one frame the CLI wrote, as the caller receives it. Raw is the line as the CLI wrote it, with
// invalid UTF-8 replaced the way the WHATWG decoder replaces it, so a frame or field the port does not know reaches
// the caller unchanged. Type and Subtype are empty when the frame has none, as for a JSON array.
type Message struct {
	Raw     json.RawMessage
	Type    string
	Subtype string
}

// Kind is the frame's type, with its subtype when it has one: system/init, result/success, assistant.
func (m Message) Kind() string {
	if m.Subtype == "" {
		return m.Type
	}
	return m.Type + "/" + m.Subtype
}

type frameShape int

const (
	frameSkipped frameShape = iota
	frameScalar
	frameMessage
)

// readFrame reads one stdout line the way the SDK's JSON.parse does: a line that is not JSON is skipped, a JSON
// value that is not an object or an array fails the query, and anything else is a message.
func readFrame(line []byte) (Message, frameShape) {
	text := whatwgUTF8(line)
	if !json.Valid(text) {
		return Message{}, frameSkipped
	}
	trimmed := bytes.TrimLeft(text, " \t\r\n")
	if len(trimmed) == 0 || (trimmed[0] != '{' && trimmed[0] != '[') {
		return Message{}, frameScalar
	}
	m := Message{Raw: text}
	if trimmed[0] == '{' {
		var head struct {
			Type    json.RawMessage `json:"type"`
			Subtype json.RawMessage `json:"subtype"`
		}
		_ = json.Unmarshal(text, &head)
		m.Type = jsonString(head.Type)
		m.Subtype = jsonString(head.Subtype)
	}
	return m, frameMessage
}

func jsonString(raw json.RawMessage) string {
	var s string
	if json.Unmarshal(raw, &s) != nil {
		return ""
	}
	return s
}

// whatwgUTF8 replaces each maximal subpart of an invalid UTF-8 sequence with one U+FFFD, as the WHATWG decoder and
// so the SDK do; Go's own decoder writes one U+FFFD per byte. A valid line comes back as the same slice.
func whatwgUTF8(b []byte) []byte {
	if utf8.Valid(b) {
		return b
	}
	out := make([]byte, 0, len(b)+8)
	for i := 0; i < len(b); {
		r, size := utf8.DecodeRune(b[i:])
		if r != utf8.RuneError || size > 1 {
			out = append(out, b[i:i+size]...)
			i += size
			continue
		}
		out = utf8.AppendRune(out, utf8.RuneError)
		i += invalidSubpart(b[i:])
	}
	return out
}

// invalidSubpart is the length of the maximal subpart of an ill-formed sequence at the start of b: the longest
// prefix of a well-formed sequence, or one byte when the first byte cannot start one (Unicode 15, table 3-8).
func invalidSubpart(b []byte) int {
	lo, hi := byte(0x80), byte(0xBF)
	var need int
	switch c := b[0]; {
	case c >= 0xC2 && c <= 0xDF:
		need = 1
	case c == 0xE0:
		need, lo = 2, 0xA0
	case c >= 0xE1 && c <= 0xEC, c == 0xEE, c == 0xEF:
		need = 2
	case c == 0xED:
		need, hi = 2, 0x9F
	case c == 0xF0:
		need, lo = 3, 0x90
	case c >= 0xF1 && c <= 0xF3:
		need = 3
	case c == 0xF4:
		need, hi = 3, 0x8F
	default:
		return 1
	}
	n := 1
	for ; n <= need && n < len(b); n++ {
		if b[n] < lo || b[n] > hi {
			break
		}
		lo, hi = 0x80, 0xBF
	}
	return n
}

const typeErrorName = "TypeError"

// TypeError ends a query whose CLI wrote a JSON value that is not an object or an array.
type TypeError struct{}

func (*TypeError) Error() string {
	return "claudesdk: Claude Code wrote a JSON line that is not an object"
}

func (*TypeError) Kind() ErrorKind { return ErrorKind{Name: typeErrorName} }

func (s *State) failWithTypeError(to Effects) {
	if s.d.Errors.Failed != "" {
		return
	}
	s.d.Errors.Failed = typeErrorName
	s.touch()
	s.closeInput(to)
}
