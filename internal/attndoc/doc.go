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
	collectPlainText(doc.Blocks, &parts)
	return strings.Join(parts, "\n")
}

func collectPlainText(blocks []Block, parts *[]string) {
	for _, blk := range blocks {
		if text := strings.TrimSpace(RunsPlainText(blk.C)); text != "" {
			*parts = append(*parts, text)
		}
		if len(blk.Kids) > 0 {
			collectPlainText(blk.Kids, parts)
		}
	}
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
