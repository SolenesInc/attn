package rustvalues

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"math/rand/v2"
	"slices"
	"strings"
	"testing"
	"unicode/utf8"

	"github.com/victorarias/attn/docs/guide"
	"github.com/victorarias/attn/internal/surface"
	"github.com/victorarias/attn/internal/surface/catalog"
)

type surfaceDice struct{ *rand.Rand }

func (d surfaceDice) oneIn(n int) bool { return d.IntN(n) == 0 }

func oneOf[T any](d surfaceDice, from ...T) T { return from[d.IntN(len(from))] }

func (d surfaceDice) id() string {
	if d.oneIn(40) {
		return oneOf(d, "", "x/y", "é", "a b")
	}
	return oneOf(d, "a", "b", "c", "d", "e", "f", "g", "h")
}

func asJSON(value any) string {
	var out bytes.Buffer
	encoder := json.NewEncoder(&out)
	encoder.SetEscapeHTML(false)
	if err := encoder.Encode(value); err != nil {
		panic(err)
	}
	return strings.TrimSuffix(out.String(), "\n")
}

type orderedObject []any

func (o orderedObject) MarshalJSON() ([]byte, error) {
	fields := []string{}
	for i := 0; i < len(o); i += 2 {
		fields = append(fields, asJSON(o[i])+":"+asJSON(o[i+1]))
	}
	return []byte("{" + strings.Join(fields, ",") + "}"), nil
}

func (d surfaceDice) word() string {
	return oneOf(d, "", "one", "two words", "a\nb", "héllo ✓", "<&>", "  ")
}

func (d surfaceDice) words() []any {
	out := []any{}
	for range d.IntN(3) {
		out = append(out, oneOf[any](d, d.word(), d.word(), "one"))
	}
	return out
}

func (d surfaceDice) wrong() any {
	return oneOf[any](d, 1, json.Number("1.50"), true, nil, "", []any{}, map[string]any{}, []any{1}, []any{[]any{1}}, map[string]any{"": "x"}, map[string]any{"a": 1})
}

func (d surfaceDice) value(prop catalog.Prop) any {
	if d.oneIn(12) {
		return d.wrong()
	}
	switch prop.Type {
	case catalog.Flag:
		return d.oneIn(2)
	case catalog.Choice:
		if d.oneIn(12) {
			return "nope"
		}
		return oneOf(d, prop.Choices...)
	case catalog.Date:
		return oneOf(d, "2026-03-01", "2024-02-29", "2026-02-29", "1900-02-29", "2000-02-29", "0000-01-01", "2026-13-01", "2026-00-10", "2026-04-31", "2026-1-01", "+202-01-01", "-001-01-01", "2026-03-01 ", "26-03-01", "２026-03-01", "")
	case catalog.Action:
		return oneOf(d, "go", "add", "")
	case catalog.Keys:
		return map[string]any{oneOf(d, "Backspace", "e", ""): oneOf(d, "delete", "")}
	case catalog.TextList:
		return d.words()
	case catalog.Rows:
		rows := []any{}
		for range d.IntN(4) {
			rows = append(rows, d.words())
		}
		return rows
	}
	return d.word()
}

func (d surfaceDice) props(kind catalog.Kind) map[string]any {
	props := map[string]any{}
	for _, prop := range kind.Props {
		if prop.Required && !d.oneIn(15) || d.oneIn(3) {
			props[prop.Name] = d.value(prop)
		}
	}
	for _, prop := range catalog.Common {
		if d.oneIn(20) {
			props[prop.Name] = d.value(prop)
		}
	}
	if d.oneIn(30) {
		props[oneOf(d, "nope", "text", "Text", "value")] = d.word()
	}
	if d.oneIn(10) {
		name := oneOf(d, "press", "change", "submit", "nope")
		if len(kind.Events) > 0 && d.oneIn(2) {
			name = kind.Events[0].Name
		}
		props["actions"] = map[string]any{name: oneOf[any](d, "go", "go", "", 1)}
		if d.oneIn(10) {
			props["actions"] = d.wrong()
		}
	}
	return props
}

func (d surfaceDice) kind() catalog.Kind {
	if d.oneIn(2) {
		kind, _ := catalog.Named(oneOf(d, "col", "col", "row", "card", "form", "steps", "text", "text", "md", "check", "choice", "field"))
		return kind
	}
	return oneOf(d, catalog.Kinds...)
}

func (d surfaceDice) node(id string, depth int) orderedObject {
	kind := d.kind()
	name := kind.Name
	if d.oneIn(40) {
		name = oneOf(d, "nope", "", "Col")
	}
	node := orderedObject{}
	if !d.oneIn(10) {
		node = append(node, oneOf(d, "id", "id", "id", "id", "ID"), id)
	}
	node = append(node, oneOf(d, "k", "k", "k", "k", "K"), name)
	if props := d.props(kind); len(props) > 0 || d.oneIn(10) {
		node = append(node, "p", props)
	}
	if depth < 3 && (kind.Children && d.oneIn(2) || d.oneIn(30)) {
		children := []any{}
		for range d.IntN(4) {
			children = append(children, d.node(d.id(), depth+1))
		}
		node = append(node, "c", children)
	}
	if d.oneIn(50) {
		field := oneOf(d, "x", "Kind", "children", "\"quoted\"", "p", "c", "id", "k")
		node = append(node, field, oneOf[any](d, 1, "s", true, nil, []any{}, []any{1}, []any{nil}, map[string]any{}, orderedObject{"z", 1}))
	}
	return node
}

func (d surfaceDice) before() any {
	if d.oneIn(2) {
		return nil
	}
	return oneOf[any](d, d.id(), "", "zz")
}

func (d surfaceDice) parent(s *surface.Surface) string {
	var held []string
	var walk func(string)
	walk = func(parent string) {
		for _, id := range s.Children(parent) {
			held = append(held, id)
			walk(id)
		}
	}
	walk(surface.Root)
	if len(held) == 0 || d.oneIn(3) {
		return oneOf(d, "", "", "", d.id(), "zz")
	}
	return oneOf(d, held...)
}

var malformedOps = []string{
	`[]`, `{}`, `"add"`, `null`, `[null]`, `[1]`, `["nope"]`, `["a<b\"c"]`, `["add"]`, `["del",1]`, `["del","a","b"]`, `["set","a",[1]]`, `["set","a","x"]`, `["set","a",3]`, `["set","a",null]`, `["set",null,{}]`, `["move","a",1,null]`,
	`["add","a",null,1,{}]`, `["add","a",null,null,5]`, `["add","a",null,null,"x"]`, `["add","a",null,null,null]`, `["add","a",null,null,[1]]`, `["add","a",null,null,{"id":"b","k":"col"}]`, `["add","a",null,null,{"x":1,"id":2}]`, `["add","a",null,null,{"ID":1,"x":2}]`,
	`["add","a",null,null,{"c":[{"c":[{"k":true}]}]}]`, `["add","a",null,null,{"c":{}}]`, `["add","a",null,null,{"c":[1,{"zz":1}]}]`, `["add","a",null,null,{"c":[{"zz":1},1]}]`, `["add","a",null,null,{"c":[null]}]`, `["add","a",null,null,{"p":[]}]`, `["add","a",null,null,{"id":1.5e3}]`,
	`["add","a",null,null,{"k":"facts","p":{"rows":[["a"]]},"p":{"tone":"muted"}}]`, `["add","a",null,null,{"k":"col","p":{"head":"x"},"P":null}]`, `["add","a",null,null,{"k":"col","c":[{"id":"q","k":"text"}],"c":[{"p":{"text":"t"}}]}]`, `["add","a",null,null,{"\u212a":"col","ID":"a"}]`,
	`["add","a",null,null,{"k":"text","p":{"text":"x","keys":{"a":"b"},"keys":{"c":"d"}}}]`, `["add","a",null,null,{"k":"text","p":{"text":"\ud800"}}]`,
}

func (d surfaceDice) op(s *surface.Surface) string {
	if d.oneIn(30) {
		return oneOf(d, malformedOps...)
	}
	id := d.id()
	switch d.IntN(12) {
	case 0, 1, 2, 3:
		node := d.node(id, 1)
		if d.oneIn(20) {
			node = d.node(d.id(), 1)
		}
		return asJSON([]any{"add", id, oneOf[any](d, d.parent(s), d.parent(s), d.parent(s), nil), d.before(), node})
	case 4, 5:
		kind, _ := catalog.Named("text")
		if node, ok := s.Node(id); ok {
			kind, _ = catalog.Named(node.Kind)
		}
		props := d.props(kind)
		if d.oneIn(5) {
			props[oneOf(d, "text", "head", "value", "rows", "tone", "drag")] = nil
		}
		return asJSON([]any{"set", id, props})
	case 6, 7:
		return asJSON([]any{"text", id, oneOf(d, "append", "append", "replace", "replace", "nope"), d.word()})
	case 8, 9, 10:
		return asJSON([]any{"move", id, d.parent(s), d.before()})
	}
	return asJSON([]any{"del", id})
}

func (d surfaceDice) wholeSurface() string {
	if d.oneIn(15) {
		return oneOf(d, `{}`, `"nodes"`, `null`, `[1]`, `[null]`, `[{"x":1}]`, `[{"id":"a","k":"col","c":[{"id":1}]}]`, `[{"id":"a","k":"col","c":[1]}]`, `[{"id":"a","k":"col","c":{}}]`, `[{"id":"a","k":"col","p":[]}]`)
	}
	top := []any{}
	for range d.IntN(6) {
		top = append(top, d.node(d.id(), 1))
	}
	return asJSON(top)
}

func (d surfaceDice) stored() string {
	if d.oneIn(2) {
		return "null"
	}
	nodes := map[string]any{}
	for range d.IntN(8) {
		id := d.id()
		if d.oneIn(20) {
			nodes[id] = oneOf[any](d, 1, "x", nil)
			continue
		}
		kind := d.kind()
		name := kind.Name
		if d.oneIn(20) {
			name = "nope"
		}
		node := map[string]any{"k": name, "parent": oneOf(d, "", "", "", d.id(), d.id(), "zz"), "at": oneOf(d, "a0", "a0", "a1", "a1V", "a2", "Zz", "b00", "", "!", "a00")}
		if props := d.props(kind); len(props) > 0 || d.oneIn(10) {
			node["p"] = props
		}
		nodes[id] = node
	}
	return asJSON(nodes)
}

func changesOf(s *surface.Surface, sorted bool) []any {
	out := []any{}
	for _, change := range s.Changes("data") {
		if change.Value == nil {
			out = append(out, []any{change.Path})
		} else {
			out = append(out, []any{change.Path, change.Value})
		}
	}
	if sorted {
		slices.SortFunc(out, func(a, b any) int { return strings.Compare(asJSON(a), asJSON(b)) })
	}
	return out
}

func decodedValue(t *testing.T, raw string) any {
	t.Helper()
	decoder := json.NewDecoder(strings.NewReader(raw))
	decoder.UseNumber()
	var value any
	if err := decoder.Decode(&value); err != nil {
		t.Fatalf("%s: %v", raw, err)
	}
	return value
}

func refusals(refused []surface.Refusal) []surface.Refusal {
	if refused == nil {
		return []surface.Refusal{}
	}
	return refused
}

func surfaceSequences(t *testing.T) []any {
	d := surfaceDice{rand.New(rand.NewPCG(7, 11))}
	var sequences []any
	for _, op := range malformedOps {
		s := surface.Load(nil)
		refused := s.Apply([]json.RawMessage{json.RawMessage(op)})
		step := map[string]any{"apply": []string{op}, "refused": refusals(refused), "changes": changesOf(s, false), "plain": surface.Plain(s)}
		sequences = append(sequences, map[string]any{"stored": "null", "steps": []any{step}, "snapshot": s.Snapshot(), "count": s.Count()})
	}
	for range 260 {
		stored := d.stored()
		s := surface.Load(decodedValue(t, stored))
		var steps []any
		for range 1 + d.IntN(6) {
			step := map[string]any{}
			resolved := false
			switch {
			case d.oneIn(4):
				frame := d.wholeSurface()
				step["replace"] = frame
				step["refused"] = refusals(s.Replace(json.RawMessage(frame)))
			case d.oneIn(12):
				base := oneOf(d, "/tmp/work", "/tmp/work/", "rel/dir", "/", "")
				step["resolve"], resolved = base, true
				s.ResolveMedia(base)
			default:
				var ops []string
				refused := []surface.Refusal{}
				for i := range 1 + d.IntN(8) {
					op := d.op(s)
					ops = append(ops, op)
					for _, one := range s.Apply([]json.RawMessage{json.RawMessage(op)}) {
						index := i
						one.Op = &index
						refused = append(refused, one)
					}
				}
				step["apply"], step["refused"] = ops, refused
			}
			step["changes"] = changesOf(s, resolved)
			step["plain"] = surface.Plain(s)
			if d.oneIn(3) {
				step["commit"] = true
				s.Commit()
			}
			steps = append(steps, step)
		}
		sequences = append(sequences, map[string]any{"stored": stored, "steps": steps, "snapshot": s.Snapshot(), "count": s.Count()})
	}
	return sequences
}

var surfaceDocuments = []string{
	`{"nodes":[{"id":"f","k":"form","p":{"submit":"Send"},"c":[{"id":"c1","k":"choice","p":{"label":"Target","options":["staging","prod"],"value":"staging","recommended":"staging"}},{"id":"t1","k":"field","p":{"label":"Tag","placeholder":"v2.0"}},{"id":"k1","k":"check","p":{"label":"Notify","checked":true}}]}]}`,
	`{"nodes":[{"id":"c2","k":"choice","p":{"label":"Flags","options":["a","b"],"multiple":true,"value":"b"}},{"id":"t2","k":"field","p":{"value":"hello"}},{"id":"b","k":"button","p":{"label":"Go"}},{"id":"g","k":"badge","p":{"text":"tag"}},{"id":"d","k":"date","p":{"value":"2026-03-01"}}]}`,
	`{"nodes":[{"id":"st","k":"steps","c":[{"id":"i1","k":"col","p":{"head":"First"},"c":[{"id":"i1.t","k":"text","p":{"text":"Alpha"}}]},{"id":"i2","k":"col"},{"id":"i3","k":"card","c":[{"id":"r","k":"row","c":[{"id":"r1","k":"md","p":{"text":"a\nb"}},{"id":"r2","k":"text","p":{"text":""}},{"id":"r3","k":"check"}]}]}]}]}`,
	`{"nodes":[{"id":"fa","k":"facts","p":{"rows":[["Branch","main"],["SHA","abc123"],["only"],[],["a","b","c"]]}},{"id":"tb","k":"table","p":{"caption":"Files","head":["File","Status"],"rows":[["a.go","ok"],["ünïcode-long-name.go"],["b","x","extra"]]}},{"id":"te","k":"table","p":{"head":["h"],"rows":[["a","  "],[]]}},{"id":"tn","k":"table","p":{"head":["",""],"rows":[]}},{"id":"md","k":"media","p":{"src":"shots/ui.png","alt":"UI shot","caption":"After fix"}},{"id":"m2","k":"media","p":{"src":"/abs/x.png"}}]}`,
}

var inputCases = []string{
	"", "   \n\t\n", "\u00a0\u2028 ", "{bad", `{"title":"empty"}`, `{"nodes":[{"id":"a","k":"text","p":{"text":"x"}}],"ops":[]}`,
	`{"title": "Deploy", "nodes": [{"id": "t", "k": "text", "p": {"text": "Ready"}}]}`,
	"{\"title\":\"Live\",\"nodes\":[]}\n{\"ops\":[[\"del\",\"a\"]]}\r\n\n{\"title\":\"Second\",\"hello\":1}\n",
	"{\"ops\":[]}\n{\"ops\":[", "{\"ops\":[]}\n{}", "{\"ops\":[]}\nnull", "{\"ops\":[]}\n5", "{\n\"ops\":[]\n}",
	`{"nodes":null}`, `{"ops":null,"nodes":null}`, `{"ops":null}`, `{"hello":0}`, `{"hello":-1}`, `{"hello":2}`, `{"hello":1.5}`, `{"hello":1e2}`, `{"hello":-0}`, `{"hello":99999999999999999999}`, `{"hello":"x"}`, `{"hello":null,"ops":[]}`,
	`{"HELLO":2,"Title":"T","x":1,"APP":"a","Surface":"s","ſurface":"long s"}`, `{"title":5}`, `{"app":[]}`, `{"surface":{}}`, `{"ops":{}}`, `{"ops":"x"}`, `{"title":"a","title":null,"ops":[1,null,"x"]}`,
	`{"ops":[]},`, `{"ops":[]}]`, `{"ops":[]}}x`, `{"ops":[]} {}`, `{"ops":[]}x`, `[1]`, `"x"`, `5`, `01`, `true`, `null`, `truex`, `nul`, `nulx`, `{"ops":[]`, `{"ops":]`, `{]`, `}`, `[}`, `[1}`, `{"a":1]`, `{"a" 1}`, `{"a",`, `{1:2}`, `{"a":1 "b"}`,
	`-`, `-x`, `1.`, `1.e`, `2e+`, `.5`, `+1`, "'", "\x60", "é", "{\"a\":1é}", "{\"a\":\"\x01\"}", "{\"a\":\"\t\"}", `{"a":"\q"}`, `{"a":"\u12g4"}`, `{"a":"\u12`, `{"a":"\u1"}`, `{"a":"\u`, `{"a":"\`, "{\"a\":\"\\\x60\"}", `{"a":"\ "}`, `{"a":"\é"}`, "{\"a\": \u00a0}", "{\"a\":1 \v}", `{"title":"\ud800x\udc00 \ud83d\ude00","ops":[]}`,
}

var inputBytes = []string{"\xff", "\xc3", "{\"a\":1\xff}", "{\"title\":\"a\xff\xfeb\",\"ops\":[]}", "{\"a\":\"\xc3", "{\"a\":\"\\\xff\"}", "{\"a\":tr\xff", "{\"ops\":[],\"\xff\":1}", "\xc2\xa0{\"ops\":[]}\xc2\xa0\xff"}

func (d surfaceDice) mutated(from string) string {
	runes := []rune(from)
	for range 1 + d.IntN(3) {
		at := d.IntN(len(runes) + 1)
		added := oneOf(d, '{', '}', '[', ']', '"', ':', ',', '.', '-', '+', 'e', '0', '7', 't', 'f', 'n', 'u', 'x', ' ', '\n', '\t', '\\', 'é', '\x01')
		switch {
		case d.oneIn(3) && at < len(runes):
			runes = slices.Delete(runes, at, at+1)
		case d.oneIn(2) && at < len(runes):
			runes[at] = added
		case d.oneIn(6):
			runes = runes[:at]
		default:
			runes = slices.Insert(runes, at, added)
		}
	}
	return string(runes)
}

func parsedInput(input string) map[string]any {
	out := map[string]any{}
	if utf8.ValidString(input) {
		out["text"] = input
	} else {
		out["hex"] = hex.EncodeToString([]byte(input))
	}
	frames, title, err := surface.ParseInput([]byte(input))
	if err != nil {
		out["error"] = err.Error()
		return out
	}
	read := []any{}
	for _, frame := range frames {
		var ops any
		if frame.Ops != nil {
			list := []string{}
			for _, op := range frame.Ops {
				list = append(list, string(op))
			}
			ops = list
		}
		var nodes any
		if len(frame.Nodes) > 0 {
			nodes = string(frame.Nodes)
		}
		read = append(read, []any{frame.Hello, frame.App, frame.Surface, frame.Title, nodes, ops})
	}
	s := surface.Load(nil)
	out["frames"], out["title"] = read, title
	out["refused"] = refusals(surface.ApplyFrames(s, frames))
	out["plain"] = surface.Plain(s)
	return out
}

func (d surfaceDice) shaped(depth int, keys []string) string {
	switch d.IntN(10) {
	case 0:
		return "null"
	case 1:
		return oneOf(d, "true", "false")
	case 2:
		return oneOf(d, "1", "0", "-1", "1.5", "1e2", "-0", "99999999999999999999")
	case 3:
		return oneOf(d, `"col"`, `"text"`, `""`, `"a"`, `"facts"`, `"card"`)
	}
	object := d.oneIn(2) || depth == 0
	if depth > 3 {
		return oneOf(d, "[]", "{}")
	}
	items := []string{}
	for range d.IntN(4) {
		item := d.shaped(depth+1, keys)
		if object {
			item = asJSON(oneOf(d, keys...)) + ":" + item
		}
		items = append(items, item)
	}
	if object {
		return "{" + strings.Join(items, ",") + "}"
	}
	return "[" + strings.Join(items, ",") + "]"
}

func (d surfaceDice) shapedInput() string {
	nodeKeys := []string{"id", "k", "p", "c", "ID", "K", "P", "C", "text", "rows", "keys", "a", "head", "options"}
	switch d.IntN(3) {
	case 0:
		return `{"ops":[["add","a",null,null,` + d.shaped(0, nodeKeys) + `],["set","a",` + d.shaped(1, nodeKeys) + `]]}`
	case 1:
		return `{"nodes":[{"id":"a","k":"card","p":` + d.shaped(1, nodeKeys) + `,"c":` + d.shaped(1, nodeKeys) + `},` + d.shaped(0, nodeKeys) + `]}`
	}
	return d.shaped(0, []string{"hello", "app", "surface", "title", "nodes", "ops", "Ops", "x"})
}

func surfaceInputs() []any {
	d := surfaceDice{rand.New(rand.NewPCG(3, 5))}
	var inputs []any
	for _, input := range slices.Concat(inputCases, inputBytes, surfaceDocuments) {
		inputs = append(inputs, parsedInput(input))
	}
	bases := []string{
		`{"title":"T","hello":1,"nodes":[{"id":"a","k":"col","c":[{"id":"b","k":"text","p":{"text":"x\n","drag":true}}]}]}`,
		`{"ops":[["add","a",null,null,{"k":"facts","p":{"rows":[["a","b"]]}}],["set","a",{"rows":[]}]]}`,
		"{\"nodes\":[]}\n{\"ops\":[[\"del\",\"a\"]],\"app\":\"x\"}",
		`{"a":[true,false,null,-12.5e+3,0,"\u0041\/\b"]}`,
	}
	for range 500 {
		inputs = append(inputs, parsedInput(d.shapedInput()))
	}
	for range 700 {
		inputs = append(inputs, parsedInput(d.mutated(oneOf(d, bases...))))
	}
	return inputs
}

func (d surfaceDice) position(keys []string) string {
	if d.oneIn(10) {
		out := oneOf(d, "a", "a", "b", "Z", "Y", "A", "z", "0", "!", "é")
		for range d.IntN(5) {
			out += oneOf(d, "0", "1", "V", "z", "Z", "A", "!", "é")
		}
		return out
	}
	return oneOf(d, keys...)
}

func positions(d surfaceDice) ([]any, []any) {
	ends := []string{
		"a0", "a1", "az", "b00", "bzz", "c000", "Zz", "Z0", "Y00", "Yzz", "X000", "a0V", "a0z", "a00V", "a1001",
		"z" + strings.Repeat("z", 26), "z" + strings.Repeat("z", 26) + "V", "z" + strings.Repeat("z", 25) + "y",
		"A" + strings.Repeat("0", 26), "A" + strings.Repeat("0", 25) + "1", "A" + strings.Repeat("0", 26) + "V", "A" + strings.Repeat("0", 25) + "1V", "y" + strings.Repeat("z", 25),
	}
	keys := slices.Clone(ends)
	var walked []string
	for range 400 {
		i := d.IntN(len(walked) + 1)
		switch d.IntN(3) {
		case 0:
			i = len(walked)
		case 1:
			i = 0
		}
		lo, hi := "", ""
		if i > 0 {
			lo = walked[i-1]
		}
		if i < len(walked) {
			hi = walked[i]
		}
		key, err := surface.Between(lo, hi)
		if err != nil {
			panic(err)
		}
		walked = slices.Insert(walked, i, key)
	}
	keys = append(keys, walked...)
	var betweens []any
	between := func(a, b string) {
		out, err := surface.Between(a, b)
		if err != nil {
			betweens = append(betweens, []any{a, b, nil, err.Error()})
		} else {
			betweens = append(betweens, []any{a, b, out})
		}
	}
	for _, key := range append(ends, "") {
		between("", key)
		between(key, "")
		for _, other := range ends {
			between(key, other)
		}
	}
	for range 2500 {
		a, b := d.position(keys), d.position(keys)
		if a > b && !d.oneIn(10) {
			a, b = b, a
		}
		if d.oneIn(10) {
			a = ""
		} else if d.oneIn(10) {
			b = ""
		}
		between(a, b)
	}
	var spreads []any
	for range 300 {
		a, b := d.position(keys), d.position(keys)
		if a > b && !d.oneIn(20) {
			a, b = b, a
		}
		if d.oneIn(6) {
			a = ""
		} else if d.oneIn(6) {
			b = ""
		}
		n := oneOf(d, 0, 1, 2, 3, 4, 5, 7, 8, 13, 30)
		out, err := surface.Spread(a, b, n)
		if err != nil {
			spreads = append(spreads, []any{a, b, n, nil, err.Error()})
		} else {
			spreads = append(spreads, []any{a, b, n, append([]string{}, out...)})
		}
	}
	return betweens, spreads
}

func surfaceCatalog() map[string]any {
	types := []string{"", "Text", "Flag", "Choice", "Date", "Action", "Keys", "TextList", "Rows"}
	props := func(list []catalog.Prop) []any {
		out := []any{}
		for _, prop := range list {
			out = append(out, []any{prop.Name, types[prop.Type], prop.Required, append([]string{}, prop.Choices...), prop.Doc})
		}
		return out
	}
	var kinds []any
	for _, kind := range catalog.Kinds {
		events := []any{}
		for _, event := range kind.Events {
			events = append(events, []any{event.Name, event.Fields, event.Doc})
		}
		kinds = append(kinds, []any{kind.Name, kind.Summary, kind.Children, props(kind.Props), events, kind.Plain, kind.Rune})
	}
	return map[string]any{
		"version": catalog.Version, "tones": catalog.Tones, "gaps": catalog.Gaps, "common": props(catalog.Common),
		"keyFields": catalog.KeyFields, "dropFields": catalog.DropFields, "kinds": kinds, "names": surface.Kinds,
		"maxDepth": surface.MaxDepth, "guideEndsWithReference": strings.HasSuffix(surface.Guide(), "\n"+surface.Reference()),
	}
}

func TestSurfaceValues(t *testing.T) {
	betweens, spreads := positions(surfaceDice{rand.New(rand.NewPCG(1, 2))})
	matches(t, "../../rust/attn-modules/testdata/surface.json", map[string]any{
		"catalog":   surfaceCatalog(),
		"sequences": surfaceSequences(t),
		"inputs":    surfaceInputs(),
		"between":   betweens,
		"spread":    spreads,
	})
}

func TestGuideValues(t *testing.T) {
	names := append(guide.Topics(), "", "nope", "Queue", "queue.md", "../queue", "reference/queue", `a\b`, "..", ".", "getting started", "\"<é>\n", "turns", "AGENTS")
	pages := map[string]any{}
	for _, name := range names {
		page, err := guide.Topic(name)
		if err != nil {
			pages[name] = []any{nil, err.Error()}
		} else {
			digest := sha256.Sum256(page)
			pages[name] = []any{hex.EncodeToString(digest[:])}
		}
	}
	matches(t, "../../rust/attn-modules/testdata/guide.json", map[string]any{
		"topics": guide.Topics(),
		"index":  string(guide.Index()),
		"pages":  pages,
	})
}
