package attndoc

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"strings"

	"github.com/yuin/goldmark/ast"
	"github.com/yuin/goldmark/text"
)

const extraKeptSource = "src_md"

type keptSource struct {
	MD   string `json:"md"`
	N    int    `json:"n"`
	Hash string `json:"h"`
}

type exportSegment struct {
	text  string
	first int
	last  int
}

func exportSegments(blocks []Block) []exportSegment {
	var segs []exportSegment
	for i := 0; i < len(blocks); {
		if md, n, ok := keptSourceOf(blocks[i:]); ok {
			segs = append(segs, exportSegment{text: md, first: i, last: i + n - 1})
			i += n
			continue
		}
		first := i
		var rendered string
		if blocks[i].T == BlockTodo {
			var group []string
			for i < len(blocks) && blocks[i].T == BlockTodo && (i == first || !hasKeptSource(blocks[i:])) {
				group = append(group, exportTodo(blocks[i], 0))
				i++
			}
			rendered = strings.Join(group, "\n")
		} else {
			rendered = exportBlock(blocks[i], 0)
			i++
		}
		if rendered != "" {
			segs = append(segs, exportSegment{text: rendered, first: first, last: i - 1})
		}
	}
	return segs
}

func hasKeptSource(blocks []Block) bool {
	_, _, ok := keptSourceOf(blocks)
	return ok
}

func keptSourceOf(blocks []Block) (string, int, bool) {
	if len(blocks) == 0 {
		return "", 0, false
	}
	raw, ok := blocks[0].Extra[extraKeptSource]
	if !ok {
		return "", 0, false
	}
	var kept keptSource
	if err := json.Unmarshal(raw, &kept); err != nil || kept.N < 1 || kept.N > len(blocks) {
		return "", 0, false
	}
	if hash, ok := sourceGroupHash(blocks[:kept.N]); !ok || hash != kept.Hash {
		return "", 0, false
	}
	return kept.MD, kept.N, true
}

func sourceGroupHash(group []Block) (string, bool) {
	clones := make([]Block, len(group))
	for i, blk := range group {
		clones[i] = CloneBlock(blk)
	}
	delete(clones[0].Extra, extraKeptSource)
	if len(clones[0].Extra) == 0 {
		clones[0].Extra = nil
	}
	canonical, err := MarshalCanonical(Doc{V: SchemaVersion, Blocks: clones})
	if err != nil {
		return "", false
	}
	sum := sha256.Sum256(canonical)
	return hex.EncodeToString(sum[:8]), true
}

func plainExport(blocks []Block) string {
	return strings.Join(exportBlocks(blocks, 0), "\n\n")
}

type sourceKeeper struct {
	src      []byte
	prevEnd  int
	disabled bool
}

func ImportMarkdownKeepingSource(md string) Doc {
	return importMarkdown(md, true)
}

func (k *sourceKeeper) keep(n ast.Node, produced []Block) {
	start := k.firstContentLine(k.prevEnd)
	end, locatable := k.nodeEnd(n, start)
	if !locatable {
		k.disabled = true
	}
	if k.disabled || end <= start {
		return
	}
	k.prevEnd = end
	if len(produced) == 0 {
		return
	}
	slice := strings.TrimRight(strings.ReplaceAll(string(k.src[start:end]), "\r\n", "\n"), "\n")
	if plainExport(produced) == slice {
		return
	}
	wantPlain := plainExport(produced)
	if reparsed := ImportMarkdown(slice).Blocks; len(reparsed) != len(produced) || plainExport(reparsed) != wantPlain {
		return
	}
	if after := ImportMarkdown(slice + "\n\ny").Blocks; len(after) != len(produced)+1 || plainExport(after[:len(produced)]) != wantPlain {
		return
	}
	if strings.HasPrefix(slice, " ") || strings.HasPrefix(slice, "\t") {
		if before := ImportMarkdown("- x\n\n" + slice).Blocks; len(before) != len(produced)+1 || plainExport(before[1:]) != wantPlain {
			return
		}
	}
	hash, ok := sourceGroupHash(produced)
	if !ok {
		return
	}
	if produced[0].Extra == nil {
		produced[0].Extra = map[string]json.RawMessage{}
	}
	produced[0].Extra[extraKeptSource] = mustRawJSON(keptSource{MD: slice, N: len(produced), Hash: hash})
}

func (k *sourceKeeper) firstContentLine(from int) int {
	pos := from
	for pos < len(k.src) {
		lineEnd := bytes.IndexByte(k.src[pos:], '\n')
		line := k.src[pos:]
		next := len(k.src)
		if lineEnd >= 0 {
			line = k.src[pos : pos+lineEnd]
			next = pos + lineEnd + 1
		}
		if len(bytes.TrimSpace(line)) > 0 {
			return pos
		}
		pos = next
	}
	return len(k.src)
}

func (k *sourceKeeper) lineEnd(pos int) int {
	if i := bytes.IndexByte(k.src[pos:], '\n'); i >= 0 {
		return pos + i
	}
	return len(k.src)
}

func (k *sourceKeeper) nodeEnd(n ast.Node, start int) (int, bool) {
	if start >= len(k.src) {
		return start, true
	}
	stop := 0
	stopIsFence := false
	locatable := true
	_ = ast.Walk(n, func(node ast.Node, entering bool) (ast.WalkStatus, error) {
		if !entering {
			return ast.WalkContinue, nil
		}
		var segments []text.Segment
		switch v := node.(type) {
		case *ast.Text:
			segments = append(segments, v.Segment)
		case *ast.RawHTML:
			for i := 0; i < v.Segments.Len(); i++ {
				segments = append(segments, v.Segments.At(i))
			}
		case *ast.HTMLBlock:
			if v.HasClosure() {
				segments = append(segments, v.ClosureLine)
			}
		}
		if node.Type() == ast.TypeBlock && node.Lines() != nil {
			for i := 0; i < node.Lines().Len(); i++ {
				segments = append(segments, node.Lines().At(i))
			}
		}
		_, isFence := node.(*ast.FencedCodeBlock)
		if isFence && node != n && node.Lines().Len() == 0 {
			locatable = false
		}
		for _, seg := range segments {
			if seg.Stop > stop {
				stop = seg.Stop
				stopIsFence = isFence
			}
		}
		return ast.WalkContinue, nil
	})
	if !locatable {
		return 0, false
	}
	end := k.lineEnd(start)
	if stop > start {
		if k.src[stop-1] == '\n' {
			stop--
		}
		end = k.lineEnd(stop)
	}
	_, topIsFence := n.(*ast.FencedCodeBlock)
	if (stop <= start && topIsFence) || stopIsFence {
		if next := strings.TrimLeft(k.lineAfter(end), "> \t"); strings.HasPrefix(next, "```") || strings.HasPrefix(next, "~~~") {
			end = k.lineEnd(end + 1)
		}
	}
	if heading, ok := n.(*ast.Heading); ok && heading.Level > 0 && k.src[start] != '#' {
		if next := k.lineAfter(end); next != "" && strings.Trim(next, "=-") == "" {
			end = k.lineEnd(end + 1)
		}
	}
	return end, true
}

func (k *sourceKeeper) lineAfter(end int) string {
	if end+1 >= len(k.src) {
		return ""
	}
	return strings.TrimSpace(string(k.src[end+1 : k.lineEnd(end+1)]))
}

func importMarkdown(md string, keepSource bool) Doc {
	fm, body, hasFM := splitLeadingFrontmatter(md)
	doc := Doc{V: SchemaVersion, Blocks: importBlocks(body, keepSource)}
	if hasFM {
		doc.Extra = map[string]json.RawMessage{extraFrontmatter: mustRawJSON(fm)}
	}
	if keepSource && !exportsBackToTheSameBlocks(doc) {
		for i := range doc.Blocks {
			delete(doc.Blocks[i].Extra, extraKeptSource)
			if len(doc.Blocks[i].Extra) == 0 {
				doc.Blocks[i].Extra = nil
			}
		}
	}
	return doc
}

func importBlocks(md string, keepSource bool) []Block {
	sum := sha256.Sum256([]byte(md))
	src := []byte(md)
	root := gfmParser().Parse(text.NewReader(src))
	imp := &mdImporter{src: src, seedHash: hex.EncodeToString(sum[:8])}
	if keepSource {
		imp.keeper = &sourceKeeper{src: src}
	}
	return imp.convertChildren(root, "")
}

func exportsBackToTheSameBlocks(doc Doc) bool {
	stripped := CloneDoc(doc)
	for i := range stripped.Blocks {
		delete(stripped.Blocks[i].Extra, extraKeptSource)
	}
	return plainExport(ImportMarkdown(ExportMarkdown(doc)).Blocks) == plainExport(stripped.Blocks)
}
