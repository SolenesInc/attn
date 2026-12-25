package attndoc

import (
	"bytes"
	"cmp"
	"encoding/json"
	"flag"
	"fmt"
	"math/rand/v2"
	"os"
	"strings"
	"testing"
)

var (
	updateEditVectors = flag.Bool("update-edit-vectors", false, "rewrite testdata/edit-vectors.json from Go")
	editVectorCount   = flag.Int("edit-vector-count", 120, "how many made-up cases of each kind -update-edit-vectors writes")
	editVectorSeed    = flag.Uint64("edit-vector-seed", 4, "the seed of the made-up cases")
)

const editVectorsPath = "testdata/edit-vectors.json"

type editVector struct {
	Kind      string          `json:"kind"`
	Doc       string          `json:"doc,omitempty"`
	Other     string          `json:"other,omitempty"`
	Ops       json.RawMessage `json:"ops,omitempty"`
	Server    json.RawMessage `json:"server,omitempty"`
	Flag      bool            `json:"flag,omitempty"`
	Old       string          `json:"old,omitempty"`
	New       string          `json:"new,omitempty"`
	Offset    int             `json:"offset,omitempty"`
	WantDoc   string          `json:"want_doc,omitempty"`
	WantOps   json.RawMessage `json:"want_ops,omitempty"`
	WantText  string          `json:"want_text,omitempty"`
	WantTexts []string        `json:"want_texts,omitempty"`
	WantErr   string          `json:"want_err,omitempty"`
}

func TestEditVectorsMatchGo(t *testing.T) {
	if *updateEditVectors {
		m := &editMaker{t: t, r: rand.New(rand.NewPCG(3, *editVectorSeed))}
		if err := os.WriteFile(editVectorsPath, oneEditVectorPerLine(t, m.vectors(*editVectorCount)), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	raw, err := os.ReadFile(editVectorsPath)
	if err != nil {
		t.Fatal(err)
	}
	var vectors []editVector
	if err := json.Unmarshal(raw, &vectors); err != nil {
		t.Fatal(err)
	}
	for i, want := range vectors {
		got, err := json.Marshal(answered(t, want))
		if err != nil {
			t.Fatal(err)
		}
		stored, err := json.Marshal(want)
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(got, stored) {
			t.Errorf("vector %d\n got %s\nwant %s", i, got, stored)
		}
	}
}

func oneEditVectorPerLine(t *testing.T, vectors []editVector) []byte {
	var b bytes.Buffer
	b.WriteString("[\n")
	for i, v := range vectors {
		raw, err := json.Marshal(v)
		if err != nil {
			t.Fatal(err)
		}
		b.Write(raw)
		if i+1 < len(vectors) {
			b.WriteByte(',')
		}
		b.WriteByte('\n')
	}
	b.WriteString("]\n")
	return b.Bytes()
}

func answered(t *testing.T, v editVector) editVector {
	v.WantDoc, v.WantOps, v.WantText, v.WantTexts, v.WantErr = "", nil, "", nil, ""
	fail := func(err error) editVector {
		v.WantErr = err.Error()
		return v
	}
	if v.Kind == "parse" {
		res := ParseTolerant([]byte(v.Doc))
		if res.RawFallback {
			v.WantErr, v.WantText = string(res.Reason), res.Detail
			return v
		}
		v.WantDoc = canonical(t, res.Doc)
		for _, repair := range res.RepairedIDs {
			v.WantTexts = append(v.WantTexts, repair.Old+" "+repair.New)
		}
		return v
	}
	doc := parsed(t, v.Doc)
	planned := func(ops []Op, err error) editVector {
		if err != nil {
			return fail(err)
		}
		next, committed, err := ApplyOps(doc, ops)
		if err != nil {
			return fail(err)
		}
		v.WantOps, v.WantDoc = opsJSON(t, committed), canonical(t, next)
		return v
	}
	switch v.Kind {
	case "apply":
		var ops []Op
		if err := json.Unmarshal(v.Ops, &ops); err != nil {
			t.Fatal(err)
		}
		return planned(ops, nil)
	case "transform":
		var client, server []Op
		if err := json.Unmarshal(v.Ops, &client); err != nil {
			t.Fatal(err)
		}
		if err := json.Unmarshal(v.Server, &server); err != nil {
			t.Fatal(err)
		}
		v.WantOps = opsJSON(t, TransformOps(client, server, v.Flag))
	case "doc_diff":
		return planned(PlanDocDiff(doc, parsed(t, v.Other)), nil)
	case "str_replace":
		return planned(PlanStrReplace(doc, v.Old, v.New, Guard{AllowDelete: v.Flag}))
	case "whole_doc":
		return planned(PlanWholeDocDiff(doc, v.New, Guard{AllowDelete: v.Flag}))
	case "patch":
		var patches []PatchOp
		if err := json.Unmarshal(v.Ops, &patches); err != nil {
			t.Fatal(err)
		}
		return planned(PlanPatch(doc, patches, Guard{AllowDelete: v.Flag}))
	case "project":
		projection, err := ProjectMarkdown(doc, ProjectOpts{Blocks: v.Flag, Section: v.Old})
		if err != nil {
			return fail(err)
		}
		v.WantText, v.WantTexts = projection.Markdown, projection.BlockIDs
	case "merge":
		merged, ids := MergeTwoWayConflict(doc, parsed(t, v.Other))
		v.WantDoc, v.WantTexts = canonical(t, merged), ids
		v.WantText = fmt.Sprint(HasSyncConflict(merged))
	case "read":
		stamp, err := Stamp(doc)
		if err != nil {
			t.Fatal(err)
		}
		v.WantText = stamp
		v.WantTexts = append([]string{Title(doc), PlainText(doc)}, DocLinks(doc)...)
	case "offset":
		units, err := UTF8ToUTF16Offset(v.Old, v.Offset)
		v.WantTexts = append(v.WantTexts, offsetText(units, err))
		at, err := UTF16ToUTF8Offset(v.Old, v.Offset)
		v.WantTexts = append(v.WantTexts, offsetText(at, err))
	default:
		t.Fatalf("unknown vector %q", v.Kind)
	}
	return v
}

func offsetText(offset int, err error) string {
	if err != nil {
		return err.Error()
	}
	return fmt.Sprint(offset)
}

func opsJSON(t *testing.T, ops []Op) json.RawMessage {
	t.Helper()
	if ops == nil {
		ops = []Op{}
	}
	raw, err := json.Marshal(ops)
	if err != nil {
		t.Fatal(err)
	}
	return raw
}

type editMaker struct {
	t   *testing.T
	r   *rand.Rand
	ids int
}

func (m *editMaker) vectors(count int) []editVector {
	var out []editVector
	add := func(v editVector) {
		out = append(out, answered(m.t, v))
	}
	for _, raw := range handwrittenJSON {
		add(editVector{Kind: "parse", Doc: raw})
	}
	for _, v := range handwrittenEdits {
		add(v)
	}
	for range count {
		base := m.doc()
		raw := canonical(m.t, base)
		add(editVector{Kind: "apply", Doc: raw, Ops: opsJSON(m.t, m.ops(base, 1+m.r.IntN(4)))})

		next, server := m.applied(base)
		_, client := m.applied(base)
		if m.r.IntN(4) == 0 {
			client = m.ops(base, 1+m.r.IntN(3))
		}
		add(editVector{Kind: "transform", Doc: raw, Ops: opsJSON(m.t, client), Server: opsJSON(m.t, server), Flag: m.r.IntN(2) == 0})

		if m.r.IntN(5) == 0 {
			next = m.doc()
		}
		add(editVector{Kind: "doc_diff", Doc: raw, Other: canonical(m.t, next)})
		add(editVector{Kind: "merge", Doc: raw, Other: canonical(m.t, next)})

		exported := ExportMarkdown(base)
		add(editVector{Kind: "str_replace", Doc: raw, Old: m.passage(base, exported), New: m.replacement(), Flag: m.r.IntN(3) == 0})
		add(editVector{Kind: "whole_doc", Doc: raw, New: m.reworded(exported), Flag: m.r.IntN(3) == 0})
		add(editVector{Kind: "patch", Doc: raw, Ops: m.patches(base), Flag: m.r.IntN(3) == 0})
		add(editVector{Kind: "project", Doc: raw, Old: m.section(base), Flag: m.r.IntN(2) == 0})
		add(editVector{Kind: "read", Doc: raw})
		add(editVector{Kind: "parse", Doc: m.damaged(raw)})
		text := m.text()
		add(editVector{Kind: "offset", Doc: "{\"v\":1,\"blocks\":[]}\n", Old: text, Offset: m.r.IntN(len(text)+4) - 1})
	}
	return out
}

func pick[T any](r *rand.Rand, from []T) T { return from[r.IntN(len(from))] }

var (
	editWords = []string{"plan", "Café", "日本", "🚀", "a|b", "*star*", "one two", "x<y & z", "\\\n", "tail ", " lead", "e\u0301", "`tick`", "~~", "[link]", "\u2028", "\\", "\"quoted\"", "\u200b"}
	editMarks = []Mark{
		{Tag: MarkBold}, {Tag: MarkItalic}, {Tag: MarkStrike}, {Tag: MarkCode}, {Tag: MarkUnderline},
		{Tag: MarkLink, Args: []json.RawMessage{json.RawMessage(`"https://x.test/a?b=1"`)}},
		{Tag: MarkColor, Args: []json.RawMessage{json.RawMessage(`"red"`)}},
		{Tag: MarkSeed, Args: []json.RawMessage{json.RawMessage(`"s-abc123"`)}},
		{Tag: MarkDoc, Args: []json.RawMessage{json.RawMessage(`"notes/a.attndoc"`)}},
	}
	editValues = []string{"true", "false", "null", `"info"`, "\"Café <e\u0301>\"", "4", "5", "1.50", "1e2", "-0", "12345678901234567890", `{"a":[1,2.0,{"b":null}]}`, `["c1","c2"]`, `""`}
	leafTypes  = []string{BlockParagraph, BlockParagraph, BlockParagraph, BlockHeading1, BlockHeading2, BlockHeading3, BlockTodo, BlockCode, BlockMermaid, BlockDivider, BlockImage, BlockRawMD, "future"}
	treeTypes  = []string{BlockBullet, BlockOrdered, BlockQuote, BlockCallout, BlockToggle, BlockTable, BlockColumns}
)

var handwrittenJSON = []string{
	"", "   ", "null", "[]", "{}", "{", `{"v":1}`, `{"v":null,"blocks":[]}`, `{"v":"1","blocks":[]}`, `{"v":1.0,"blocks":[]}`, `{"v":2,"blocks":[]}`,
	`{"v":1,"blocks":null}`, `{"v":1,"blocks":{}}`, `{"v":1,"blocks":[]} x`, "\u00a0{\"v\":1,\"blocks\":[]}\u0085", `{"v":1,"blocks":[],"blocks":[{"id":"a","t":"p"}]}`,
	`{"v":1,"page":null,"blocks":[]}`, `{"v":1,"page":{},"blocks":[]}`, `{"v":1,"page":{"width":""},"blocks":[]}`, `{"v":1,"page":{"width":null,"z":1.50},"blocks":[]}`, `{"v":1,"page":{"width":3},"blocks":[]}`, `{"v":1,"page":[],"blocks":[]}`,
	`{"v":1,"blocks":[null]}`, `{"v":1,"blocks":[{"id":3,"t":"p"}]}`, `{"v":1,"blocks":[{"id":null,"t":"p"},{"t":"p"},{"id":"","t":"p"}]}`, `{"v":1,"blocks":[{"id":"a"}]}`, `{"v":1,"blocks":[{"id":"a","t":null}]}`, `{"v":1,"blocks":[{"id":"a","t":""}]}`,
	`{"v":1,"blocks":[{"id":"a","t":"p","attrs":null,"c":null,"kids":null}]}`, `{"v":1,"blocks":[{"id":"a","t":"p","attrs":[]}]}`, `{"v":1,"blocks":[{"id":"a","t":"p","c":"x"}]}`, `{"v":1,"blocks":[{"id":"a","t":"p","c":[1]}]}`, `{"v":1,"blocks":[{"id":"a","t":"p","c":[null]}]}`,
	`{"v":1,"blocks":[{"id":"a","t":"p","c":[["x",null]]}]}`, `{"v":1,"blocks":[{"id":"a","t":"p","c":[[null,[]]]}]}`, `{"v":1,"blocks":[{"id":"a","t":"p","c":[["x",[]]]}]}`, `{"v":1,"blocks":[{"id":"a","t":"p","c":[["x",[[]]]]}]}`, `{"v":1,"blocks":[{"id":"a","t":"p","c":[["x",[["b",1.50,{"z":1,"a":2}]]]]}]}`,
	`{"v":1,"blocks":[{"id":"a","t":"p","kids":{}}]}`, `{"v":1,"blocks":[{"id":"a","t":"p","kids":[{"id":"a","t":"p"}]},{"id":"a","t":"p"},{"id":"a_dup2","t":"p"}]}`,
	`{"v":1,"blocks":[{"id":"\ud800","t":"p","c":["\ud83d\ude00 \ud83d x \ude00 \u0000\u001f\u007f\/\b\f"]}]}`, "{\"v\":1,\"blocks\":[{\"id\":\"a\",\"t\":\"p\",\"c\":[\"raw\ttab\"]}]}", `{"v":1,"blocks":[{"id":"a","t":"p","c":["\q"]}]}`, `{"v":1,"blocks":[{"id":"a","t":"p","c":["\u12"]}]}`,
	`{"v":1,"n":[-0,0.0,1E5,-1.5e-7,12345678901234567890123],"blocks":[]}`, `{"v":1,"n":01,"blocks":[]}`, `{"v":1,"n":1.,"blocks":[]}`, `{"v":1,"n":-,"blocks":[]}`, `{"v":1,"n":[1,],"blocks":[]}`, `{"v":1,"n":{"a":1,},"blocks":[]}`, `{"v":1,"n":nul,"blocks":[]}`,
	"{\"v\":1,\r\n<<<<<<< a\r\n=======\r\n\"blocks\":[]}", "{\"v\":1,\n<<<<<<<\n>>>>>>> b\n\"blocks\":[]}", "{\"v\":1,\n=======\n\"blocks\":[]}",
}

const hello = `{"v":1,"blocks":[{"id":"a","t":"p","c":["hello"]}]}`

const colouredList = `{"v":1,"blocks":[{"id":"l","t":"ul","kids":[{"id":"a","t":"li","c":[["One.",[["color","red"]]]]},{"id":"b","t":"li","c":["Read ",["x",[["code"]]]," first. Two."],"kids":[{"id":"n","t":"ol","kids":[{"id":"m","t":"li","c":["Deep."]}]}]},{"id":"c","t":"li","c":[["Three.",[["color","blue"]]]],"kids":[{"id":"p","t":"p","c":["Four."]}]}]}]}`

const lockItem = `{"v":1,"blocks":[{"id":"l","t":"ul","kids":[{"id":"a","t":"li","c":["Run it through it: ",["flock ~/.cache/s-m4nrce-heavy.lock <command>",[["code"]]],". It waits for its turn. If ",["journalctl -k -b",[["code"]]]," shows ",["BUG",[["code"]]],", stop."]}]}]}`

const buriedItem = `{"v":1,"blocks":[{"id":"a","t":"p","c":[["Two",[["code"]]]," or One.\n- Buried."]}]}`

var handwrittenEdits = []editVector{
	{Kind: "str_replace", Doc: hello, Old: "hello", New: " | *x*\n--- | ---\n# a" + strings.Repeat("é", 8)},
	{Kind: "apply", Doc: hello, Ops: json.RawMessage(`[{"op":"frob"}]`)},
	{Kind: "apply", Doc: hello, Ops: json.RawMessage(`[{"op":"insert","block":{"id":"x","t":"quote","kids":[{"id":"y","t":"quote","kids":[{"id":"d","t":"p","c":["inner"]}]},{"id":"d","t":"p","c":["outer"]}]}},{"op":"delete","block_id":"d"}]`)},
	{Kind: "str_replace", Doc: colouredList, Old: "One.", New: "One.\n- New `code` item."},
	{Kind: "str_replace", Doc: colouredList, Old: "One.", New: "One.\n- New item."},
	{Kind: "str_replace", Doc: colouredList, Old: "Read x first. Two.", New: "Read it.\n- New item."},
	{Kind: "str_replace", Doc: colouredList, Old: "Deep.", New: "Deep.\n   2. Deeper."},
	{Kind: "str_replace", Doc: colouredList, Old: "Two.", New: "Two,\nand *more*."},
	{Kind: "str_replace", Doc: colouredList, Old: "Read", New: "Do *read*"},
	{Kind: "str_replace", Doc: lockItem, Old: "through it: `flock ~/.cache/s-m4nrce-heavy.lock <command>`.", New: "through it: `flock -o ~/.cache/s-m4nrce-heavy.lock <command>`. The `-o` keeps a background process from holding the slot."},
	{Kind: "str_replace", Doc: colouredList, Old: "One.", New: "One.\n  - Below."},
	{Kind: "str_replace", Doc: hello, Old: "hello", New: "hello\n==="},
	{Kind: "whole_doc", Doc: `{"v":1,"blocks":[{"id":"t","t":"table","attrs":{"col_order":["left"],"cols":{"left":{"w":100}}},"kids":[{"id":"r","t":"tr","attrs":{"header":true},"kids":[{"id":"c","t":"td","attrs":{"col":"left"},"c":["Name"]}]}]}]}`, New: "| Name |\n| --- |\n| Ada |\n"},
	{Kind: "str_replace", Doc: colouredList, Old: "Read x", New: "Read it.\n- New item."},
	{Kind: "str_replace", Doc: `{"v":1,"blocks":[{"id":"a","t":"p","c":[["It holds.",[["b"]]]," Then stop."]}]}`, Old: "It holds.", New: "It holds.\n- Café."},
	{Kind: "str_replace", Doc: colouredList, Old: "Four.", New: "Four.\n- `Five`."},
	{Kind: "str_replace", Doc: buriedItem, Old: "One.", New: "`One`."},
	{Kind: "str_replace", Doc: buriedItem, Old: "Two", New: "`Two`"},
	{Kind: "str_replace", Doc: buriedItem, Old: "Buried.", New: "Buried,\nand more."},
	{Kind: "str_replace", Doc: buriedItem, Old: "One.\n- Bur", New: "One.\n- New.\n- Bur"},
	{Kind: "str_replace", Doc: `{"v":1,"blocks":[{"id":"t","t":"table","kids":[{"id":"r","t":"tr","kids":[{"id":"c","t":"td","c":["One."]}]}]}]}`, Old: "One.", New: "One.\n- `New`."},
}

func (m *editMaker) text() string {
	var b strings.Builder
	for range 1 + m.r.IntN(4) {
		b.WriteString(pick(m.r, editWords))
		if m.r.IntN(2) == 0 {
			b.WriteByte(' ')
		}
	}
	return b.String()
}

func (m *editMaker) runs() []Run {
	var out []Run
	for range m.r.IntN(4) {
		run := Run{Text: m.text()}
		for range m.r.IntN(3) {
			run.Marks = append(run.Marks, pick(m.r, editMarks))
		}
		out = append(out, run)
	}
	return coalesceRuns(out)
}

func (m *editMaker) id() string {
	m.ids++
	return fmt.Sprintf("b%d", m.ids)
}

func (m *editMaker) attrs(b *Block) {
	set := func(key, raw string) {
		if b.Attrs == nil {
			b.Attrs = map[string]json.RawMessage{}
		}
		b.Attrs[key] = json.RawMessage(raw)
	}
	switch b.T {
	case BlockTodo:
		set("checked", pick(m.r, []string{"true", "false"}))
	case BlockHeading3:
		if m.r.IntN(2) == 0 {
			set("level", pick(m.r, []string{"3", "4", "5", "4.0"}))
		}
	case BlockCallout:
		set("tone", pick(m.r, []string{`"warning"`, `"note"`, `"danger"`}))
	case BlockCode:
		set("lang", pick(m.r, []string{`"go"`, `""`}))
	case BlockImage:
		set("src", `"a.png"`)
		set("alt", `"A [b] <c> e\u0301"`)
	case BlockOrdered:
		set("start", pick(m.r, []string{"1", "3"}))
	}
	if m.r.IntN(6) == 0 {
		set(pick(m.r, []string{"zeta", "width", AttrSyncConflict}), pick(m.r, editValues[:2]))
	}
	if m.r.IntN(12) == 0 {
		set("other", pick(m.r, editValues))
	}
	if m.r.IntN(12) == 0 {
		b.Extra = map[string]json.RawMessage{"future": json.RawMessage(pick(m.r, editValues))}
	}
}

func (m *editMaker) block(depth int) Block {
	if depth == 0 || m.r.IntN(3) > 0 {
		b := Block{ID: m.id(), T: pick(m.r, leafTypes)}
		if b.T != BlockDivider && b.T != BlockImage {
			b.C = m.runs()
		}
		m.attrs(&b)
		return b
	}
	b := Block{ID: m.id(), T: pick(m.r, treeTypes)}
	kid := func() Block { return m.block(depth - 1) }
	switch b.T {
	case BlockBullet, BlockOrdered:
		kid = func() Block {
			item := Block{ID: m.id(), T: BlockListItem, C: m.runs()}
			if depth > 1 && m.r.IntN(3) == 0 {
				item.Kids = []Block{m.block(depth - 1)}
			}
			return item
		}
	case BlockTable:
		kid = func() Block {
			row := Block{ID: m.id(), T: BlockTableRow}
			for range 2 {
				row.Kids = append(row.Kids, Block{ID: m.id(), T: BlockTableCell, C: m.runs()})
			}
			return row
		}
	case BlockColumns:
		kid = func() Block { return Block{ID: m.id(), T: BlockColumn, Kids: []Block{m.block(depth - 1)}} }
	case BlockToggle:
		b.C = m.runs()
	}
	for range 1 + m.r.IntN(3) {
		b.Kids = append(b.Kids, kid())
	}
	m.attrs(&b)
	return b
}

func (m *editMaker) doc() Doc {
	m.ids = 0
	doc := Doc{V: SchemaVersion}
	for range 1 + m.r.IntN(5) {
		doc.Blocks = append(doc.Blocks, m.block(2))
	}
	if m.r.IntN(5) == 0 {
		doc.Page = &Page{Width: "wide"}
	}
	if m.r.IntN(6) == 0 {
		doc.Extra = map[string]json.RawMessage{extraFrontmatter: json.RawMessage(`"---\ntype: note\n---\n\n"`)}
	}
	return doc
}

func (m *editMaker) anyID(doc Doc) string {
	if m.r.IntN(25) == 0 {
		return pick(m.r, []string{"", "missing"})
	}
	ids := collectOrderedBlockIDs(doc.Blocks)
	if len(ids) == 0 {
		return "missing"
	}
	return pick(m.r, ids)
}

func (m *editMaker) offset(doc Doc, id string, from int) int {
	blk := findBlockPtr(doc.Blocks, id)
	if blk == nil {
		return m.r.IntN(5)
	}
	text := RunsPlainText(blk.C)
	at := from + m.r.IntN(max(0, len(text)-from)+1)
	if m.r.IntN(30) == 0 {
		return at + m.r.IntN(3)
	}
	for at < len(text) && !isUTF8Boundary(text, at) {
		at++
	}
	return at
}

func (m *editMaker) op(doc Doc) Op {
	id := m.anyID(doc)
	switch m.r.IntN(12) {
	case 0:
		blk := m.block(1)
		return Op{Op: OpInsert, ParentID: pick(m.r, []string{"", "", m.anyID(doc)}), Index: m.r.IntN(6), Block: &blk}
	case 1:
		return Op{Op: OpDelete, BlockID: id}
	case 2, 3:
		return Op{Op: OpMove, BlockID: id, ParentID: pick(m.r, []string{"", m.anyID(doc)}), Index: m.r.IntN(6)}
	case 4:
		if m.r.IntN(3) == 0 {
			return Op{Op: OpSetAttr, Key: "page.width", Value: json.RawMessage(pick(m.r, []string{`"wide"`, `""`, "null", "3"}))}
		}
		return Op{Op: OpSetAttr, BlockID: id, Key: pick(m.r, []string{"checked", "zeta", "", "level"}), Value: json.RawMessage(pick(m.r, editValues))}
	case 5:
		blk := m.block(1)
		if old := findBlockPtr(doc.Blocks, id); old != nil && m.r.IntN(2) == 0 {
			blk = CloneBlock(*old)
			blk.C = m.runs()
		}
		id = cmp.Or(id, "missing")
		blk.ID = id
		return Op{Op: OpReplace, BlockID: id, Block: &blk}
	case 6, 7:
		op := Op{Op: OpSplice, BlockID: id, At: m.offset(doc, id, 0)}
		if m.r.IntN(2) == 0 {
			op.Del = max(0, m.offset(doc, id, op.At)-op.At)
		}
		if m.r.IntN(3) > 0 {
			op.Ins = m.text()
		}
		return op
	case 8, 9:
		start, end := m.offset(doc, id, 0), m.offset(doc, id, 0)
		if start > end && m.r.IntN(10) > 0 {
			start, end = end, start
		}
		mark := pick(m.r, editMarks)
		return Op{Op: OpFormat, BlockID: id, Start: start, End: end, Mark: &mark, Mode: pick(m.r, []string{FormatAdd, FormatRemove})}
	case 10:
		return Op{Op: OpSplit, BlockID: id, At: m.offset(doc, id, 0), NewID: m.id(), NewType: pick(m.r, []string{"", "", BlockParagraph, BlockTodo})}
	default:
		return Op{Op: OpJoin, TargetID: id, SourceID: cmp.Or(m.anyID(doc), "missing")}
	}
}

func (m *editMaker) ops(doc Doc, count int) []Op {
	m.ids += 100
	var out []Op
	cur := doc
	for range count {
		op := m.op(cur)
		out = append(out, op)
		if next, _, err := ApplyOps(cur, []Op{op}); err == nil {
			cur = next
		}
	}
	return out
}

func (m *editMaker) applied(doc Doc) (Doc, []Op) {
	m.ids += 100
	var out []Op
	cur := doc
	for want := 1 + m.r.IntN(3); len(out) < want; {
		if next, committed, err := ApplyOps(cur, []Op{m.op(cur)}); err == nil {
			cur = next
			out = append(out, committed...)
		}
	}
	return cur, out
}

func (m *editMaker) cut(text string) string {
	runes := []rune(text)
	if len(runes) == 0 {
		return "missing"
	}
	from := m.r.IntN(len(runes))
	return string(runes[from:min(len(runes), from+1+m.r.IntN(12))])
}

func (m *editMaker) passage(doc Doc, exported string) string {
	switch m.r.IntN(8) {
	case 0:
		return "missing"
	case 1, 2:
		return m.cut(PlainText(doc))
	case 3:
		return ""
	default:
		return m.cut(exported)
	}
}

func (m *editMaker) replacement() string {
	switch m.r.IntN(5) {
	case 0:
		return ""
	case 1:
		return m.text() + "\n\n" + m.text()
	case 2:
		return "**" + m.text() + "** and [a](b)"
	default:
		return m.text()
	}
}

func (m *editMaker) reworded(exported string) string {
	switch m.r.IntN(8) {
	case 0:
		return exported
	case 1:
		return strings.ReplaceAll(exported, "\n", "\r\n") + "\r\nTail.\r\n"
	case 2:
		return "# New\n\n" + exported
	case 3:
		return "---\ntype: other\n---\n" + exported
	case 4:
		return strings.Join(strings.Split(exported, "\n\n")[1:], "\n\n")
	default:
		return strings.Replace(exported, m.cut(exported), m.replacement(), 1)
	}
}

func (m *editMaker) section(doc Doc) string {
	switch m.r.IntN(5) {
	case 0, 1:
		return ""
	case 2:
		return m.anyID(doc)
	default:
		return strings.ToUpper(m.cut(PlainText(doc)))
	}
}

func (m *editMaker) patches(doc Doc) json.RawMessage {
	var out []PatchOp
	for range 1 + m.r.IntN(3) {
		op := m.op(doc)
		p := PatchOp{
			Op: string(op.Op), ID: op.BlockID, Parent: op.ParentID, Index: op.Index, Block: op.Block, Key: op.Key, Value: op.Value,
			At: op.At, Del: op.Del, Ins: op.Ins, Start: op.Start, End: op.End, Mark: op.Mark, Mode: op.Mode, NewID: op.NewID, NewType: op.NewType,
			TargetID: op.TargetID, SourceID: op.SourceID,
		}
		switch {
		case p.Op == "insert" && m.r.IntN(2) == 0:
			p.Op, p.After = "insert_after", m.anyID(doc)
		case p.Op == "split" && m.r.IntN(2) == 0:
			p.NewID = ""
		case p.Op == "splice" && m.r.IntN(12) == 0:
			p.At = -1
		case p.Op == "move" && m.r.IntN(12) == 0:
			p.Index = -1
		case p.Op == "format" && m.r.IntN(3) == 0:
			p.Mode = pick(m.r, []string{"", "toggle"})
		case p.Op == "delete" && m.r.IntN(12) == 0:
			p.Op = "remove"
		}
		if (p.Op == "insert" || p.Op == "insert_after" || p.Op == "replace") && m.r.IntN(2) == 0 {
			p.Block, p.Markdown = nil, m.reworded(m.text()+"\n\n- "+m.text())
		}
		out = append(out, p)
	}
	raw, err := json.Marshal(out)
	if err != nil {
		m.t.Fatal(err)
	}
	return raw
}

func (m *editMaker) damaged(raw string) string {
	runes := []rune(raw)
	for range 1 + m.r.IntN(2) {
		at := m.r.IntN(len(runes))
		switch m.r.IntN(3) {
		case 0:
			runes = append(runes[:at:at], runes[at+1:]...)
		case 1:
			runes = append(runes[:at:at], append([]rune{pick(m.r, []rune("{}[]\",:0ntf\\ \n"))}, runes[at:]...)...)
		default:
			end := min(len(runes), at+1+m.r.IntN(20))
			runes = append(runes[:end:end], runes[at:]...)
		}
	}
	return string(runes)
}
