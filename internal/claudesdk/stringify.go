package claudesdk

import (
	"cmp"
	"encoding/json"
	"math"
	"slices"
	"strconv"
	"strings"
	"unicode/utf16"
	"unicode/utf8"
)

func jsNumber(f float64) string {
	if f == 0 {
		return "0"
	}
	if a := math.Abs(f); a >= 1e21 || a < 1e-6 {
		mantissa, exponent, _ := strings.Cut(strconv.FormatFloat(f, 'e', -1, 64), "e")
		return mantissa + "e" + exponent[:1] + strings.TrimLeft(exponent[1:], "0")
	}
	return strconv.FormatFloat(f, 'f', -1, 64)
}

// JSONStringify is JSON.stringify(JSON.parse(raw)): a text JSON.parse refuses comes back as it is.
func JSONStringify(raw json.RawMessage) string {
	if !json.Valid(raw) {
		return string(raw)
	}
	w := jsWriter{in: string(raw)}
	w.value()
	return w.out.String()
}

// jsWriter writes the valid JSON text in as JavaScript would write the value it holds.
type jsWriter struct {
	in  string
	out strings.Builder
}

// peek skips white space and is the byte after it.
func (w *jsWriter) peek() byte {
	w.in = strings.TrimLeft(w.in, " \t\r\n")
	return w.in[0]
}

func (w *jsWriter) value() {
	switch w.peek() {
	case '{':
		w.object()
	case '[':
		w.array()
	case '"':
		w.str()
	case 't', 'f', 'n':
		end := strings.IndexByte(w.in, 'e') + 1
		if w.in[0] == 'n' {
			end = len("null")
		}
		w.out.WriteString(w.in[:end])
		w.in = w.in[end:]
	default:
		w.number()
	}
}

func (w *jsWriter) array() {
	w.out.WriteByte('[')
	w.in = w.in[1:]
	for i := 0; w.peek() != ']'; i++ {
		if i > 0 {
			w.in = w.in[1:]
			w.out.WriteByte(',')
		}
		w.value()
	}
	w.in = w.in[1:]
	w.out.WriteByte(']')
}

type jsMember struct {
	key, value string
	index      int
}

// object writes the members as a JavaScript object enumerates them: array indexes in ascending order, then the other
// keys in the order they first appeared, each with its last value.
func (w *jsWriter) object() {
	w.in = w.in[1:]
	outer := w.out
	var members []jsMember
	at := map[string]int{}
	part := func(write func()) string {
		w.out = strings.Builder{}
		write()
		return w.out.String()
	}
	for w.peek() != '}' {
		if len(members) > 0 {
			w.in = w.in[1:]
			w.peek()
		}
		key := part(w.str)
		w.peek()
		w.in = w.in[1:]
		value := part(w.value)
		if i, seen := at[key]; seen {
			members[i].value = value
			continue
		}
		at[key] = len(members)
		members = append(members, jsMember{key, value, arrayIndex(key[1 : len(key)-1])})
	}
	w.in = w.in[1:]
	slices.SortStableFunc(members, func(a, b jsMember) int { return cmp.Compare(a.index, b.index) })
	w.out = outer
	w.out.WriteByte('{')
	for i, m := range members {
		if i > 0 {
			w.out.WriteByte(',')
		}
		w.out.WriteString(m.key + ":" + m.value)
	}
	w.out.WriteByte('}')
}

// arrayIndex is the array index key spells, or math.MaxInt.
func arrayIndex(key string) int {
	n, err := strconv.ParseUint(key, 10, 32)
	if err != nil || n == math.MaxUint32 || strconv.FormatUint(n, 10) != key {
		return math.MaxInt
	}
	return int(n)
}

func (w *jsWriter) number() {
	end := strings.IndexFunc(w.in, func(r rune) bool { return !strings.ContainsRune("+-.0123456789eE", r) })
	if end < 0 {
		end = len(w.in)
	}
	f, _ := strconv.ParseFloat(w.in[:end], 64)
	w.in = w.in[end:]
	if math.IsInf(f, 0) {
		w.out.WriteString("null")
		return
	}
	w.out.WriteString(jsNumber(f))
}

func (w *jsWriter) str() {
	w.out.WriteByte('"')
	w.in = w.in[1:]
	for w.in[0] != '"' {
		if w.in[0] != '\\' {
			r, size := utf8.DecodeRuneInString(w.in)
			w.out.WriteRune(r)
			w.in = w.in[size:]
			continue
		}
		w.escape()
	}
	w.in = w.in[1:]
	w.out.WriteByte('"')
}

// escape reads one escape sequence, or the two of a surrogate pair. A surrogate with no partner stays escaped.
func (w *jsWriter) escape() {
	c := w.in[1]
	if c != 'u' {
		w.in = w.in[2:]
		if c == '/' {
			w.out.WriteByte('/')
			return
		}
		w.out.WriteString("\\" + string(c))
		return
	}
	r := w.hex()
	if utf16.IsSurrogate(r) && strings.HasPrefix(w.in, "\\u") {
		after := w.in
		if pair := utf16.DecodeRune(r, w.hex()); pair != utf8.RuneError {
			w.out.WriteRune(pair)
			return
		}
		w.in = after
	}
	switch {
	case utf16.IsSurrogate(r), r < 0x20 && !strings.ContainsRune("\b\f\n\r\t", r):
		hex := strconv.FormatInt(int64(r), 16)
		w.out.WriteString("\\u" + strings.Repeat("0", 4-len(hex)) + hex)
	default:
		w.out.WriteString(strings.NewReplacer("\"", "\\\"", "\\", "\\\\", "\b", "\\b", "\f", "\\f", "\n", "\\n", "\r", "\\r", "\t", "\\t").Replace(string(r)))
	}
}

func (w *jsWriter) hex() rune {
	n, _ := strconv.ParseUint(w.in[2:6], 16, 16)
	w.in = w.in[6:]
	return rune(n)
}
