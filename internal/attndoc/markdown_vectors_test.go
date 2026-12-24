package attndoc

import (
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"math/rand/v2"
	"os"
	"regexp"
	"slices"
	"strings"
	"testing"
	"unicode"

	"github.com/yuin/goldmark/util"
)

var updateVectors = flag.Bool("update-markdown-vectors", false, "rewrite testdata/markdown-vectors.json and rust/attn-markdown's goldmark tables from Go")

const (
	markdownVectorsPath = "testdata/markdown-vectors.json"
	goldmarkTablesPath  = "../../rust/attn-markdown/src/goldmark/tables.rs"
)

type importVector struct {
	Markdown string `json:"markdown"`
	Doc      string `json:"doc"`
	Exported string `json:"exported"`
}

type exportVector struct {
	Doc      string `json:"doc"`
	Exported string `json:"exported"`
}

type markdownVectors struct {
	Imports []importVector `json:"imports"`
	Exports []exportVector `json:"exports"`
}

func TestMarkdownVectorsMatchGo(t *testing.T) {
	if *updateVectors {
		var v markdownVectors
		for _, md := range madeUpMarkdown() {
			v.Imports = append(v.Imports, imported(t, md))
		}
		for _, doc := range madeUpDocs() {
			raw := canonical(t, doc)
			v.Exports = append(v.Exports, exportVector{Doc: raw, Exported: ExportMarkdown(parsed(t, raw))})
		}
		if err := os.WriteFile(markdownVectorsPath, oneVectorPerLine(t, v), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	raw, err := os.ReadFile(markdownVectorsPath)
	if err != nil {
		t.Fatal(err)
	}
	var v markdownVectors
	if err := json.Unmarshal(raw, &v); err != nil {
		t.Fatal(err)
	}
	for _, want := range v.Imports {
		if got := imported(t, want.Markdown); got != want {
			t.Errorf("markdown %q\n got %+v\nwant %+v", want.Markdown, got, want)
		}
	}
	for _, want := range v.Exports {
		if got := ExportMarkdown(parsed(t, want.Doc)); got != want.Exported {
			t.Errorf("document %s\n got %q\nwant %q", want.Doc, got, want.Exported)
		}
	}
}

func TestRustGoldmarkTablesMatchGo(t *testing.T) {
	raw, err := os.ReadFile(goldmarkTablesPath)
	if err != nil {
		t.Fatal(err)
	}
	want := goldmarkTables(raw)
	if names := len(entityName.FindAll(want, -1)); names != goldmarkEntities {
		t.Fatalf("%s names %d entities, goldmark has %d; restore the missing names", goldmarkTablesPath, names, goldmarkEntities)
	}
	if *updateVectors {
		if err := os.WriteFile(goldmarkTablesPath, want, 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	if !bytes.Equal(raw, want) {
		t.Errorf("%s differs from goldmark's tables; run go test ./internal/attndoc -run TestRustGoldmarkTables -update-markdown-vectors", goldmarkTablesPath)
	}
}

func imported(t *testing.T, md string) importVector {
	doc := ImportMarkdown(md)
	return importVector{Markdown: md, Doc: canonical(t, doc), Exported: ExportMarkdown(doc)}
}

func canonical(t *testing.T, doc Doc) string {
	t.Helper()
	raw, err := MarshalCanonical(doc)
	if err != nil {
		t.Fatal(err)
	}
	return string(raw)
}

func parsed(t *testing.T, raw string) Doc {
	t.Helper()
	doc, err := ParseStrict([]byte(raw))
	if err != nil {
		t.Fatal(err)
	}
	return doc
}

func oneVectorPerLine(t *testing.T, v markdownVectors) []byte {
	var b bytes.Buffer
	line := func(i, count int, item any) {
		raw, err := json.Marshal(item)
		if err != nil {
			t.Fatal(err)
		}
		b.Write(raw)
		if i < count-1 {
			b.WriteByte(',')
		}
		b.WriteByte('\n')
	}
	b.WriteString("{\"imports\": [\n")
	for i, item := range v.Imports {
		line(i, len(v.Imports), item)
	}
	b.WriteString("], \"exports\": [\n")
	for i, item := range v.Exports {
		line(i, len(v.Exports), item)
	}
	b.WriteString("]}\n")
	return b.Bytes()
}

func madeUpMarkdown() []string {
	r := rand.New(rand.NewPCG(1, 2))
	docs := slices.Clone(markdownExamples)
	for range 1500 {
		docs = append(docs, mutated(r))
	}
	return docs
}

func mutated(r *rand.Rand) string {
	pick := func(from []string) string { return from[r.IntN(len(from))] }
	var s string
	if r.IntN(6) == 0 {
		for range 1 + r.IntN(30) {
			s += pick(markdownTokens)
		}
		return strings.ToValidUTF8(s, "?")
	}
	for range 1 + r.IntN(2) {
		s += pick(markdownExamples)
	}
	for range 1 + r.IntN(6) {
		at := r.IntN(len(s) + 1)
		switch r.IntN(4) {
		case 0, 1:
			s = s[:at] + pick(markdownTokens) + s[at:]
		case 2:
			s = s[:at] + s[min(len(s), at+1+r.IntN(4)):]
		case 3:
			lines := strings.Split(s, "\n")
			for i := range lines {
				lines[i] = pick(linePrefixes) + lines[i]
			}
			s = strings.Join(lines, "\n")
		}
	}
	return strings.ToValidUTF8(s, "?")
}

var linePrefixes = []string{"", "", "> ", "  ", "    ", "- ", "\t", "1. "}

var markdownTokens = []string{
	"*", "**", "***", "_", "__", "`", "``", "```", "~", "~~", "~~~", "[", "]", "(", ")", "![", "](", "][", "<", ">", "</",
	"- ", "+ ", "* ", "1. ", "2) ", "# ", "## ", "===", "---", "***", "|", "|-|-|", ":-:", "\\", "\\|", "\n", "\n\n", "\t", " ", "  ", "    ",
	"&amp;", "&#35;", "&#x1F600;", "&#0;", "&nope;", "\"", "'", "=", ":", "/", "https://a.b", "www.a.b", "ftp://a.b/c", "a@b.c", "[!NOTE]",
	"[ ] ", "[x] ", "\u00a0", "\u20ac", "\u00e9", "\u1e9e", "\ufffd", "\x00", "<!--", "-->", "<?", "?>", "<br>", "<div>", "</div>", "<pre>",
	"[a]: b\n", "[a]", "\r\n", "\r", ";", "{", "a", "b c", "foo",
}

var markdownExamples = []string{
	"",
	"\n\n",
	"plain words\nover two lines\n",
	"# One\n## Two ##\n### Three #\n#### Four\n##### Five\n###### Six\n####### Seven\n#\n#no space\n",
	"Title\n===\n\nSmaller\n---\n\n    ===\n",
	"***\n---\n___\n * * *\n-  -  -\n--\n",
	"*a* **b** ***c*** _d_ __e__ a_b_c **f*g***h* *i**j*\n",
	"*a **b _c ~~d~~ c_ b** a*\n",
	"~~gone~~ ~one~ ~~~three~~~ a~~b~~c ~~ not ~~\n",
	"a *b* \"*c*\" (*d*) \u20ac*e* \u00a0*f*\n",
	"`code` ``a ` b`` ` x ` `  ` `open\n",
	"`a\nb` and `` `c` ``\n",
	"hard  \nbreak\\\nand     \nmore\nsoft \nend  \n",
	"a<br>b<BR/>c<br />d <b class=\"x\" id='y' z>e</b > <!-- c --> <?p q?> <!DOCTYPE x> <![CDATA[ z ]]>\n",
	"<a  b=c d = \"e\nf\" /> <a b> <1> < a> <a b='c\n> <a-b:c>\n",
	"a <!--> b --> <!---> c <!-- d -- e -->\n",
	"\\* \\a \\\\ \\| &amp; &copy; &#65; &#x41; &#X42; &#0; &#xD800; &#1234567; &#12345678; &nope; &amp\n",
	"[a](b) [c](d \"t\") [e](<f g> 't') [h](i (t)) [j]() [k](l m) [n](o\n\"p\") [q](r(s)t) [u](v\\)w)\n",
	"![pic](a.png)\n\n![  ](b.png \"t\")\n\ntext ![c](d) and ![](e)\n\n![*f* [g](h)](i)\n",
	"[a [b](c) d](e) [`]`](f) [*g](h)* ![[i](j)](k)\n",
	"[one][Two] [two][] [TWO] [three]\n\n[two]: /url 'title'\n[Stra\u00dfe]: <a b> \"t\nu\"\n[x]: y z\n\n[STRASSE] [x]\n",
	"[a]: b\n[a]: c\n[d]:\n  /e\n  (f)\ntext [d] [a]\n",
	"[long label\nover lines]: /u\n\n[long   label over lines] [\\]]\n\n[\\]]: /v\n[]: /w\n[ ]: /z\n",
	"[a]: b \"open\nstill\n\n[a]\n",
	"[a]: b 'one'\nafter\n\n[a]: b 'one' two\n\n[c]: <d\n\n[e]: f\"g\"\n",
	"<https://a.b/c?d=e&f> <mailto:x@y.z> <x@y.z> <a.b> <ab:> <a+b.c:d e>\n",
	"https://a.b/c_d_ (https://a.b/c(d)) https://a.b/c&amp; https://a.b. www.a.b/x*y* http://a ftp://a.b/c, x@y.z. x@y a:x@y.z\n",
	"*https://a.b/c* _www.a.b_ ~~x@y.z~~ [https://a.b](c) `https://a.b` xhttps://a.b https://a.b:80/x?y=z#w'\n",
	"www.a.b/&quot; www.a_b.c www. https:// http://a_b.c_d www.a.b)) mailto:x@y.z www.joe@example.COM x.y+z-1@y-z.w_ \u20achttps://a.b\n",
	"- a\n- b\n\n  c\n- d\n\n\n- e\n+ f\n* g\n",
	"- a\n  - b\n    - c\n\n      d\n  - e\n- f\n\ng\n",
	"-\n  a\n-\n\n  b\n- \n-\tc\n-     d\n",
	"1. a\n2. b\n   - c\n\n7. d\n8) e\n0. f\n1234567890. g\n",
	"3. a\n\n   b\n\n       c\n4. d\n",
	"text\n- a\ntext\n2. b\ntext\n1. c\ntext\n-\n",
	"- [ ] a\n- [x] b *c*\n- [X]  d\n- [y] e\n- [ ]f\n",
	"- [ ] a\n  - [x] b\n    more\n\n  para\n- c\n",
	"- [ ] a\n- [x]\n\n1. [x] b\n2. c\n",
	"- [ ]   a\n\n  ```\n  x\n  ```\n\n  > q\n",
	"- # a\n- ---\n- ```\n  b\n- > c\n- | d |\n  |---|\n",
	"- a\n\n      b\n\n    c\n   d\n e\nf\n",
	"> a\n> b\nlazy\n\n> c\n\n> d\n>\n> e\n>f\n>\tg\n>\n",
	"> > a\n> b\n>> c\n\n> - d\n> e\n\n> ```\n> f\ng\n",
	"> [!NOTE]\n> a *b*\n>\n> - c\n\n> [!tip] d\n\n> [!IMPORTANT]\n\n> [!Warning]\n>\n> e\n\n> [!CAUTION]\n> ## f\n\n> [!OTHER]\n> g\n\n> [!NOTE]h\n",
	"> [!NOTE] **bold** rest\n> next\n\n> *[!TIP]* a\n\n> # [!NOTE]\n",
	"```go\nx := 1\n\n\ty\n```\n\n~~~ py  extra \n```\n~~~~\n\n````\n```\n````\n\n```Mermaid\na-->b\n```\n",
	"  ```\n    a\n  b\n c\n  ```\n\n``` a`b\nx\n\n```\nunclosed\n",
	"```\n```\n\n~~~a&amp;b\\*\n~~~\n",
	"    a\n\n      b\n    \n\n\tc\n\t\td\n\ne\n    f\n",
	"| a | b |\n|:--|--:|\n| c | d |\n| e |\n| f | g | h |\nplain\n\nafter\n",
	"a|b|c\n:-:|---|-\n`x\\|y`|*z*|\\|\n\n| a |\n| - |\n\n|a|b|\n|-|\n",
	"| a |\n|---|---|\n| b \\\\| c |\n\nintro\n| h |\n|---|\n| https://a.b/c_d_ |\n",
	"a\n|-\n\n| a | b\n --- | :--- \n| c<br>d | [e](f \"g|h\") |\n> q\n",
	"| a | b |\n| = | - |\n\n| a | b |\n    | - | - |\n",
	"<div>\n*a*\n\n*b*\n</div>\n\n<!-- c\n\nd -->\ne\n\n<?f\n\n?>\n\n<!G\n>\n\n<![CDATA[\n\n]]>\nh\n",
	"<script>\n\na\n</script> b\n\n<pre>\nc\n\n</PRE>\n\n<style\nd\n\n</style>\n\n<textarea>e\n",
	"text\n<div>\na\n\ntext\n<i>\nb\n\n<i>\n\n</i >\nc\n\n<a href=\"x\">\n*d*\n",
	"<details>\n<summary>s</summary>\n\nin\n\n</details>\n\n   <p>\n    x\n\n    <p>\n",
	"- <div>\n  a\n\n  b\n- <!-- c\n\n  d -->\n",
	"---\ntitle: a\ntags:\n  - b\n# c\nk.l-m_n:\n---\n\n\n# d\n",
	"---\n---\na\n",
	"---\nnot yaml\n---\na\n",
	"---\na: b\n",
	"---\r\na: b\r\n---\r\n\r\nc\r\n",
	"---\na:b\n---\nc\n",
	"---\n: a\n---\n",
	"a\r\nb\r\n\r\n- c\r\n- d\r\n\r\n```\r\ne\r\n```\r\n",
	"a\x00b\n\n\u00e9\u20ac *\u00e9*\n\n[\u0394]: x\n[\u03b4]\n",
	"[\u1e9e]: x\n[SS] [ss]\n\n[a\\]b]: y\n[a\\]b]\n",
	"\ta\n\n - b\n\n\tc\n\n\t- d\n",
	"-\ta\n\n\tb\n\n\t\tc\n>\t\td\n",
	"*a\n\n* b*\n\n**\n\n**a\n**\n",
	"****a**** **a*b**c* *a**b**c* **a *b* c** __a_b__c_\n",
	"a**\"b\"**c a__b__c __a__b *(a)*b _(a)_b\n",
	"[a][b][c]\n\n[b]: x\n[c]: y\n\n[a][ b ] [a]\n[b] ![b] ![d][c] ![c][]\n",
	"[a](<b\nc>) [a](<b\\>c>) [a](b\\*c&amp;d) [a](b \"c\\\"d\") [a](b 'c' ) [a]( b )\n",
	"a\\\r\nb  \r\nc\r\n",
	"[a]: b\n===\nc\n\n[d]: e\n---\n",
	"text\n- \n\n- a\n# b\n- # c\n  d\n",
	"[a]: b\n\"c\" d\n\n[e]: f\n 'g\n h'\n\n[a][e]\n",
	"[a](b \"c\nd\") [a\nb][c\nd]\n\n[c d]: e\n",
	"- a\n   \tb\n\n-\t\tc\n",
	"---\na: b\n---\n  ",
	"&; & &#xZ; &#; " + "&" + strings.Repeat("a", 40) + "; ~~~~~a~~~~~\n",
	"[" + strings.Repeat("a", 1000) + "]: b\n\n[" + strings.Repeat("a", 1000) + "] [c][" + strings.Repeat("a", 1000) + "]\n",
	"[a](b(c(d(e)))) [a](b(c) [a](\n) [a](b \"c\" d)\n",
}

func madeUpDocs() []Doc {
	r := rand.New(rand.NewPCG(3, 4))
	docs := make([]Doc, 0, 600)
	for range 600 {
		doc := Doc{V: SchemaVersion}
		if r.IntN(8) == 0 {
			doc.Extra = map[string]json.RawMessage{"frontmatter": pickRaw(r, `"---\na: b\n---\n\n"`, `7`, `null`)}
		}
		next := 0
		for range r.IntN(4) {
			doc.Blocks = append(doc.Blocks, madeUpBlock(r, &next, 0))
		}
		docs = append(docs, doc)
	}
	return docs
}

func pickRaw(r *rand.Rand, from ...string) json.RawMessage {
	return json.RawMessage(from[r.IntN(len(from))])
}

var madeUpBlockTypes = []string{
	BlockParagraph, BlockHeading1, BlockHeading2, BlockHeading3, BlockBullet, BlockOrdered, BlockListItem, BlockTodo, BlockTodo, BlockQuote,
	BlockCallout, BlockToggle, BlockCode, BlockMermaid, BlockDivider, BlockImage, BlockTable, BlockTable, BlockColumns, BlockColumn, BlockRawMD, "from_a_later_attn",
}

func madeUpBlock(r *rand.Rand, next *int, depth int) Block {
	return madeUpBlockOf(r, next, depth, madeUpBlockTypes[r.IntN(len(madeUpBlockTypes))])
}

func madeUpBlockOf(r *rand.Rand, next *int, depth int, t string) Block {
	*next++
	blk := Block{ID: fmt.Sprintf("b_%d", *next), T: t, Attrs: map[string]json.RawMessage{}}
	attr := func(key string, values ...string) {
		if r.IntN(5) > 0 {
			blk.Attrs[key] = pickRaw(r, values...)
		}
	}
	kids := func(count int, types ...string) {
		if depth > 3 {
			return
		}
		for range r.IntN(count + 1) {
			if len(types) == 0 || r.IntN(8) == 0 {
				blk.Kids = append(blk.Kids, madeUpBlock(r, next, depth+1))
				continue
			}
			blk.Kids = append(blk.Kids, madeUpBlockOf(r, next, depth+1, types[r.IntN(len(types))]))
		}
	}
	switch t {
	case BlockHeading3:
		attr("level", "4", "5", "6", "3", "7", "-1", `"5"`, "null", "4.5")
	case BlockBullet, BlockOrdered:
		attr("start", "0", "1", "3", "99", "-2", `"2"`, "2.0", "null")
		kids(3, BlockListItem, BlockListItem, BlockTodo)
	case BlockListItem, BlockTodo:
		attr("checked", "true", "false", "null", `"true"`, "1")
		kids(2)
	case BlockCallout:
		attr("tone", `"info"`, `"Tip"`, `"important"`, `"warning"`, `"caution"`, `"DANGER"`, `"error"`, `"T\u0130P"`, "3")
		kids(2)
	case BlockQuote, BlockToggle, BlockColumn, "from_a_later_attn":
		kids(2)
	case BlockColumns:
		kids(3, BlockColumn)
	case BlockCode:
		attr("lang", `"go"`, `""`, "null", "1")
	case BlockImage:
		attr("src", `"a.png"`, `"a b(c).png"`, "null")
		attr("alt", `"a [b] \\ c"`, `""`, "false")
	case BlockTable:
		attr("col_order", `["c1","c2"]`, `["c2","c1","c1"]`, `[]`, `["c1",null]`, `["c1",2]`, "null", `"c1"`)
		attr("cols", `{"c1":{"align":"center"},"c2":{"align":"right"}}`, `{"c1":{"align":"left"},"c2":null}`, `{"c1":{"align":3},"c2":{"align":"right"}}`, `{"c1":{"align":null},"c2":{"align":"center"}}`, `{"c2":{"align":"right"},"c1":4}`, "[]")
		kids(3, BlockTableRow)
	case BlockTableRow:
		attr("header", "true", "true", "false", `"true"`)
		kids(3, BlockTableCell)
	case BlockTableCell:
		attr("col", `"c1"`, `"c2"`, `"c3"`, `""`, "5")
	}
	for range r.IntN(5) {
		blk.C = append(blk.C, madeUpRun(r))
	}
	return blk
}

func madeUpRun(r *rand.Rand) Run {
	texts := []string{"a", "b c", " d ", "\t", " ", "e\nf", "\n", "g|h", "`", "``i`", "```", " ```` ", "", "*j*", "\u00e9\u00a0", "k\\"}
	marks := []Mark{
		{Tag: MarkBold}, {Tag: MarkItalic}, {Tag: MarkStrike}, {Tag: MarkCode}, {Tag: MarkUnderline},
		{Tag: MarkLink}, markWith(MarkLink, `"https://a.b"`), markWith(MarkLink, `"c"`), markWith(MarkLink, "null"), markWith(MarkLink, "7"),
		{Tag: MarkSeed}, markWith(MarkSeed, `"s-1"`), markWith(MarkDoc, `"d.md"`), markWith(MarkDoc, `""`), markWith(MarkColor, `"red"`),
	}
	run := Run{Text: texts[r.IntN(len(texts))]}
	for range r.IntN(4) {
		run.Marks = append(run.Marks, marks[r.IntN(len(marks))])
	}
	return run
}

func markWith(tag, arg string) Mark {
	return Mark{Tag: tag, Args: []json.RawMessage{json.RawMessage(arg)}}
}

// _html5entitiesLength in goldmark v1.8.6's util/html5entities.gen.go.
const goldmarkEntities = 2124

var entityName = regexp.MustCompile(`(?m)^\s+\(?\s*"([^"]+)",`)

func goldmarkTables(previous []byte) []byte {
	var b bytes.Buffer
	fmt.Fprintln(&b, "// Written from goldmark by TestRustGoldmarkTablesMatchGo in internal/attndoc/markdown_vectors_test.go.")
	fmt.Fprintln(&b, "#[rustfmt::skip]")
	fmt.Fprintln(&b, "pub(super) static PUNCT: &[(u32, u32)] = &[")
	start := rune(-1)
	for r := rune(0); r <= unicode.MaxRune+1; r++ {
		inside := r <= unicode.MaxRune && util.IsPunctRune(r)
		if inside && start < 0 {
			start = r
		}
		if !inside && start >= 0 {
			fmt.Fprintf(&b, "    (0x%x, 0x%x),\n", start, r-1)
			start = -1
		}
	}
	fmt.Fprintln(&b, "];")
	fmt.Fprintln(&b, "#[rustfmt::skip]")
	fmt.Fprintln(&b, "pub(super) static ENTITIES: &[(&str, &str)] = &[")
	for _, match := range entityName.FindAllSubmatch(previous, -1) {
		if entity, ok := util.LookUpHTML5EntityByName(string(match[1])); ok {
			fmt.Fprintf(&b, "    (%q, \"%s\"),\n", match[1], rustEscaped(string(entity.Characters)))
		}
	}
	fmt.Fprintln(&b, "];")
	fmt.Fprintln(&b, "#[rustfmt::skip]")
	fmt.Fprintln(&b, "pub(super) static CASE_FOLDINGS: &[(char, &str)] = &[")
	for r := rune(0x80); r <= unicode.MaxRune; r++ {
		if r >= 0xD800 && r <= 0xDFFF {
			continue
		}
		if folded := string(util.DoFullUnicodeCaseFolding([]byte(string(r)))); folded != string(r) {
			fmt.Fprintf(&b, "    ('\\u{%x}', \"%s\"),\n", r, rustEscaped(folded))
		}
	}
	fmt.Fprintln(&b, "];")
	return b.Bytes()
}

func rustEscaped(s string) string {
	var b strings.Builder
	for _, r := range s {
		fmt.Fprintf(&b, "\\u{%x}", r)
	}
	return b.String()
}
