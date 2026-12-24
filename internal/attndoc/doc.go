package attndoc

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"path/filepath"
	"strings"
	"unicode"
)

const (
	SchemaVersion = 1
	FileExt       = ".attndoc"
)

const (
	BlockParagraph = "p"
	BlockHeading1  = "h1"
	BlockHeading2  = "h2"
	BlockHeading3  = "h3"
	BlockBullet    = "ul"
	BlockOrdered   = "ol"
	BlockListItem  = "li"
	BlockTodo      = "todo"
	BlockQuote     = "quote"
	BlockCallout   = "callout"
	BlockToggle    = "toggle"
	BlockCode      = "code"
	BlockMermaid   = "mermaid"
	BlockDivider   = "divider"
	BlockImage     = "image"
	BlockTable     = "table"
	BlockTableRow  = "tr"
	BlockTableCell = "td"
	BlockColumns   = "columns"
	BlockColumn    = "col"
	BlockRawMD     = "raw_md"
)

const (
	MarkBold      = "b"
	MarkItalic    = "i"
	MarkStrike    = "s"
	MarkUnderline = "u"
	MarkCode      = "code"
	MarkLink      = "link"
	MarkColor     = "color"
	MarkBg        = "bg"
	MarkSeed      = "seed"
	MarkSession   = "session"
	MarkPR        = "pr"
	MarkCrew      = "crew"
	MarkDoc       = "doc"
)

type Doc struct {
	V      int
	Page   *Page
	Blocks []Block
	Extra  map[string]json.RawMessage
}

type Page struct {
	Width string
	Extra map[string]json.RawMessage
}

func (p *Page) isEmpty() bool {
	return p == nil || (p.Width == "" && len(p.Extra) == 0)
}

type Block struct {
	ID    string
	T     string
	Attrs map[string]json.RawMessage
	C     []Run
	Kids  []Block
	Extra map[string]json.RawMessage
}

type Run struct {
	Text  string
	Marks []Mark
}

type Mark struct {
	Tag  string
	Args []json.RawMessage
}

func IsAttnDocPath(p string) bool {
	return strings.EqualFold(filepath.Ext(strings.TrimSpace(p)), FileExt)
}

func IsRichBlock(blockType string) bool {
	switch blockType {
	case BlockParagraph, BlockHeading1, BlockHeading2, BlockHeading3,
		BlockBullet, BlockOrdered, BlockListItem, BlockTodo,
		BlockQuote, BlockCode, BlockDivider:
		return false
	default:
		return true
	}
}

func StampBytes(raw []byte) string {
	sum := sha256.Sum256(raw)
	return hex.EncodeToString(sum[:])
}

func Stamp(doc Doc) (string, error) {
	raw, err := MarshalCanonical(doc)
	if err != nil {
		return "", err
	}
	return StampBytes(raw), nil
}

func CloneDoc(doc Doc) Doc {
	cp := Doc{
		V:      doc.V,
		Blocks: make([]Block, len(doc.Blocks)),
	}
	if doc.Page != nil {
		p := &Page{Width: doc.Page.Width}
		if len(doc.Page.Extra) > 0 {
			p.Extra = make(map[string]json.RawMessage, len(doc.Page.Extra))
			for k, v := range doc.Page.Extra {
				p.Extra[k] = cloneRaw(v)
			}
		}
		cp.Page = p
	}
	if len(doc.Extra) > 0 {
		cp.Extra = make(map[string]json.RawMessage, len(doc.Extra))
		for k, v := range doc.Extra {
			cp.Extra[k] = cloneRaw(v)
		}
	}
	for i := range doc.Blocks {
		cp.Blocks[i] = CloneBlock(doc.Blocks[i])
	}
	return cp
}

func CloneBlock(b Block) Block {
	cp := Block{
		ID: b.ID,
		T:  b.T,
	}
	if len(b.Attrs) > 0 {
		cp.Attrs = make(map[string]json.RawMessage, len(b.Attrs))
		for k, v := range b.Attrs {
			cp.Attrs[k] = cloneRaw(v)
		}
	}
	if len(b.C) > 0 {
		cp.C = make([]Run, len(b.C))
		for i, r := range b.C {
			cp.C[i] = Run{Text: r.Text, Marks: cloneMarksDeep(r.Marks)}
		}
	}
	if len(b.Kids) > 0 {
		cp.Kids = make([]Block, len(b.Kids))
		for i := range b.Kids {
			cp.Kids[i] = CloneBlock(b.Kids[i])
		}
	}
	if len(b.Extra) > 0 {
		cp.Extra = make(map[string]json.RawMessage, len(b.Extra))
		for k, v := range b.Extra {
			cp.Extra[k] = cloneRaw(v)
		}
	}
	return cp
}

func cloneMarksDeep(marks []Mark) []Mark {
	if len(marks) == 0 {
		return nil
	}
	cp := make([]Mark, len(marks))
	for i, m := range marks {
		var args []json.RawMessage
		if len(m.Args) > 0 {
			args = make([]json.RawMessage, len(m.Args))
			for j, a := range m.Args {
				args[j] = cloneRaw(a)
			}
		}
		cp[i] = Mark{Tag: m.Tag, Args: args}
	}
	return cp
}

func DeterministicBlockID(seedHash, structuralPath string) string {
	sum := sha256.Sum256([]byte(seedHash + ":" + structuralPath))
	return "b_" + hex.EncodeToString(sum[:4])
}

func RunsPlainText(runs []Run) string {
	if len(runs) == 0 {
		return ""
	}
	var b strings.Builder
	for _, r := range runs {
		b.WriteString(r.Text)
	}
	return b.String()
}

func Title(doc Doc) string {
	return firstHeadingText(doc.Blocks)
}

func firstHeadingText(blocks []Block) string {
	for _, blk := range blocks {
		if blk.T == BlockHeading1 {
			if text := strings.TrimSpace(RunsPlainText(blk.C)); text != "" {
				return text
			}
		}
		if text := firstHeadingText(blk.Kids); text != "" {
			return text
		}
	}
	return ""
}

func PlainText(doc Doc) string {
	var parts []string
	visitPlainParts(doc.Blocks, func(_ []Run, part string) { parts = append(parts, part) })
	return strings.Join(parts, "\n")
}

func visitPlainParts(blocks []Block, visit func(runs []Run, part string)) {
	for _, blk := range blocks {
		if part := strings.TrimSpace(RunsPlainText(blk.C)); part != "" {
			visit(blk.C, part)
		}
		visitPlainParts(blk.Kids, visit)
	}
}

// PlainLink is a link of a doc whose words start at byte At of the doc's plain text.
type PlainLink struct {
	At   int
	Href string
}

func PlainTextLinks(doc Doc) (string, []PlainLink) {
	var text strings.Builder
	var links []PlainLink
	visitPlainParts(doc.Blocks, func(runs []Run, part string) {
		if text.Len() > 0 {
			text.WriteByte('\n')
		}
		at := text.Len() - leadingSpace(RunsPlainText(runs))
		text.WriteString(part)
		within := ""
		for _, r := range runs {
			href, words := linkOf(r), leadingSpace(r.Text)
			if href != within {
				within = ""
			}
			if words < len(r.Text) && href != within {
				links = append(links, PlainLink{At: at + words, Href: href})
				within = href
			}
			at += len(r.Text)
		}
	})
	return text.String(), links
}

func leadingSpace(s string) int {
	return len(s) - len(strings.TrimLeftFunc(s, unicode.IsSpace))
}

func linkOf(r Run) string {
	href := ""
	for _, m := range r.Marks {
		if m.Tag == MarkLink && len(m.Args) > 0 {
			_ = json.Unmarshal(m.Args[0], &href)
		}
	}
	return href
}

func DocLinks(doc Doc) []string {
	var out []string
	collectDocLinks(doc.Blocks, &out)
	return out
}

func collectDocLinks(blocks []Block, out *[]string) {
	for _, blk := range blocks {
		for _, r := range blk.C {
			for _, m := range r.Marks {
				if (m.Tag == MarkLink || m.Tag == MarkDoc) && len(m.Args) > 0 {
					var target string
					if err := json.Unmarshal(m.Args[0], &target); err == nil && target != "" {
						*out = append(*out, target)
					}
				}
			}
		}
		if len(blk.Kids) > 0 {
			collectDocLinks(blk.Kids, out)
		}
	}
}

func (b Block) AttrString(key string) (string, bool) {
	raw, ok := b.Attrs[key]
	if !ok {
		return "", false
	}
	var v string
	if err := json.Unmarshal(raw, &v); err != nil {
		return "", false
	}
	return v, true
}

func (b Block) AttrBool(key string) (bool, bool) {
	raw, ok := b.Attrs[key]
	if !ok {
		return false, false
	}
	var v bool
	if err := json.Unmarshal(raw, &v); err != nil {
		return false, false
	}
	return v, true
}

func (b Block) AttrInt(key string) (int, bool) {
	raw, ok := b.Attrs[key]
	if !ok {
		return 0, false
	}
	var v int
	if err := json.Unmarshal(raw, &v); err != nil {
		return 0, false
	}
	return v, true
}

func (b Block) AttrStringSlice(key string) ([]string, bool) {
	raw, ok := b.Attrs[key]
	if !ok {
		return nil, false
	}
	var v []string
	if err := json.Unmarshal(raw, &v); err != nil {
		return nil, false
	}
	return v, true
}

func mustRawJSON(v any) json.RawMessage {
	data, err := json.Marshal(v)
	if err != nil {
		panic(fmt.Sprintf("attndoc: marshal attr: %v", err))
	}
	return json.RawMessage(data)
}
