package attndoc

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"path/filepath"
	"strings"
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
	MarkBold   = "b"
	MarkItalic = "i"
	MarkStrike = "s"
	MarkCode   = "code"
	MarkLink   = "link"
	MarkSeed   = "seed"
	MarkDoc    = "doc"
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

func StampBytes(raw []byte) string {
	sum := sha256.Sum256(raw)
	return hex.EncodeToString(sum[:])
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
