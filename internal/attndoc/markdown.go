package attndoc

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"unicode/utf8"

	"github.com/yuin/goldmark/ast"
	extast "github.com/yuin/goldmark/extension/ast"
	"github.com/yuin/goldmark/text"
	"github.com/yuin/goldmark/util"
)

var (
	brTagOnce sync.Once
	brTagVal  *regexp.Regexp
)

func brTagRE() *regexp.Regexp {
	brTagOnce.Do(func() {
		brTagVal = regexp.MustCompile(`(?i)^<br\s*/?>$`)
	})
	return brTagVal
}

func ImportMarkdown(md string) Doc {
	fm, body, hasFM := splitLeadingFrontmatter(md)
	doc := Doc{V: SchemaVersion, Blocks: importBlocks(body)}
	if hasFM {
		doc.Extra = map[string]json.RawMessage{extraFrontmatter: mustRawJSON(fm)}
	}
	return doc
}

func importBlocks(md string) []Block {
	sum := sha256.Sum256([]byte(md))
	src := []byte(md)
	root := gfmParser().Parse(text.NewReader(src))
	imp := &mdImporter{src: src, seedHash: hex.EncodeToString(sum[:8])}
	return imp.convertChildren(root, "")
}

type mdImporter struct {
	src      []byte
	seedHash string
}

func (m *mdImporter) nextID(path string) string {
	return DeterministicBlockID(m.seedHash, path)
}

func (m *mdImporter) convertChildren(parent ast.Node, prefix string) []Block {
	var out []Block
	idx := 0
	for n := parent.FirstChild(); n != nil; n = n.NextSibling() {
		path := strconv.Itoa(idx)
		if prefix != "" {
			path = prefix + "." + path
		}
		blocks := m.convertNode(n, path)
		out = append(out, blocks...)
		idx++
	}
	return out
}

func (m *mdImporter) convertNode(n ast.Node, path string) []Block {
	switch node := n.(type) {
	case *ast.Heading:
		t := BlockHeading3
		var attrs map[string]json.RawMessage
		switch node.Level {
		case 1:
			t = BlockHeading1
		case 2:
			t = BlockHeading2
		case 3:
			t = BlockHeading3
		default:
			attrs = map[string]json.RawMessage{"level": mustRawJSON(node.Level)}
		}
		return []Block{{
			ID:    m.nextID(path),
			T:     t,
			Attrs: attrs,
			C:     m.collectRuns(node, nil),
		}}

	case *ast.Paragraph:
		if img, ok := singleImageParagraph(node); ok {
			attrs := map[string]json.RawMessage{
				"src": mustRawJSON(string(img.Destination)),
			}
			alt := strings.TrimSpace(RunsPlainText(m.collectRuns(img, nil)))
			if alt != "" {
				attrs["alt"] = mustRawJSON(alt)
			}
			return []Block{{
				ID:    m.nextID(path),
				T:     BlockImage,
				Attrs: attrs,
			}}
		}
		return []Block{{
			ID: m.nextID(path),
			T:  BlockParagraph,
			C:  m.collectRuns(node, nil),
		}}

	case *ast.TextBlock:
		return []Block{{
			ID: m.nextID(path),
			T:  BlockParagraph,
			C:  m.collectRuns(node, nil),
		}}

	case *ast.FencedCodeBlock:
		lang := strings.TrimSpace(string(node.Language(m.src)))
		code := m.linesText(node)
		if strings.EqualFold(lang, "mermaid") {
			return []Block{{
				ID: m.nextID(path),
				T:  BlockMermaid,
				C:  nonEmptyPlainRun(code),
			}}
		}
		var attrs map[string]json.RawMessage
		if lang != "" {
			attrs = map[string]json.RawMessage{"lang": mustRawJSON(lang)}
		}
		return []Block{{
			ID:    m.nextID(path),
			T:     BlockCode,
			Attrs: attrs,
			C:     nonEmptyPlainRun(code),
		}}

	case *ast.CodeBlock:
		code := m.linesText(node)
		return []Block{{
			ID: m.nextID(path),
			T:  BlockCode,
			C:  nonEmptyPlainRun(code),
		}}

	case *ast.ThematicBreak:
		return []Block{{
			ID: m.nextID(path),
			T:  BlockDivider,
		}}

	case *ast.Blockquote:
		if tone, kids, ok := m.parseCallout(node, path); ok {
			return []Block{{
				ID:    m.nextID(path),
				T:     BlockCallout,
				Attrs: map[string]json.RawMessage{"tone": mustRawJSON(tone)},
				Kids:  kids,
			}}
		}
		return []Block{{
			ID:   m.nextID(path),
			T:    BlockQuote,
			Kids: m.convertChildren(node, path),
		}}

	case *ast.List:
		if !node.IsOrdered() && isTaskList(node) {
			var todos []Block
			itemIdx := 0
			for item := node.FirstChild(); item != nil; item = item.NextSibling() {
				itemPath := path + "." + strconv.Itoa(itemIdx)
				todos = append(todos, m.convertTodoItem(item, itemPath))
				itemIdx++
			}
			return todos
		}
		listType := BlockBullet
		var attrs map[string]json.RawMessage
		if node.IsOrdered() {
			listType = BlockOrdered
			if node.Start != 1 {
				attrs = map[string]json.RawMessage{"start": mustRawJSON(node.Start)}
			}
		}
		var items []Block
		itemIdx := 0
		for item := node.FirstChild(); item != nil; item = item.NextSibling() {
			itemPath := path + "." + strconv.Itoa(itemIdx)
			if !node.IsOrdered() && itemHasTaskCheckbox(item) {
				items = append(items, m.convertTodoItem(item, itemPath))
			} else {
				items = append(items, m.convertListItem(item, itemPath))
			}
			itemIdx++
		}
		return []Block{{
			ID:    m.nextID(path),
			T:     listType,
			Attrs: attrs,
			Kids:  items,
		}}

	case *extast.Table:
		return []Block{m.convertTable(node, path)}

	case *ast.HTMLBlock:
		raw := m.rawLinesText(node)
		if node.HasClosure() {
			closure := node.ClosureLine
			raw += string(closure.Value(m.src))
		}
		raw = strings.TrimRight(raw, "\n")
		return []Block{{
			ID: m.nextID(path),
			T:  BlockRawMD,
			C:  nonEmptyPlainRun(raw),
		}}

	default:
		raw := strings.TrimRight(m.linesText(n), "\n")
		if raw == "" {
			return nil
		}
		return []Block{{
			ID: m.nextID(path),
			T:  BlockRawMD,
			C:  nonEmptyPlainRun(raw),
		}}
	}
}

func (m *mdImporter) parseCallout(bq *ast.Blockquote, path string) (string, []Block, bool) {
	first, ok := bq.FirstChild().(*ast.Paragraph)
	if !ok {
		return "", nil, false
	}
	runs := m.collectRuns(first, nil)
	if len(runs) == 0 {
		return "", nil, false
	}
	plain := RunsPlainText(runs)
	tone, rest, matched := cutCalloutMarker(plain)
	if !matched {
		return "", nil, false
	}

	var kids []Block
	kidIdx := 0
	if trimmedRest := strings.TrimSpace(rest); trimmedRest != "" {
		trimmedRuns := trimLeadingMarker(runs, len(plain)-len(rest))
		if len(trimmedRuns) > 0 {
			kids = append(kids, Block{
				ID: m.nextID(path + "." + strconv.Itoa(kidIdx)),
				T:  BlockParagraph,
				C:  trimmedRuns,
			})
			kidIdx++
		}
	}
	for sib := first.NextSibling(); sib != nil; sib = sib.NextSibling() {
		sibPath := path + "." + strconv.Itoa(kidIdx)
		kids = append(kids, m.convertNode(sib, sibPath)...)
		kidIdx++
	}
	return tone, kids, true
}

func cutCalloutMarker(s string) (tone, rest string, ok bool) {
	markers := []struct {
		prefix string
		tone   string
	}{
		{"[!NOTE]", "info"},
		{"[!TIP]", "tip"},
		{"[!IMPORTANT]", "important"},
		{"[!WARNING]", "warning"},
		{"[!CAUTION]", "caution"},
	}
	upper := strings.ToUpper(s)
	for _, mk := range markers {
		if strings.HasPrefix(upper, mk.prefix) {
			after := s[len(mk.prefix):]
			if after == "" || after[0] == '\n' || after[0] == ' ' {
				return mk.tone, strings.TrimLeft(after, " \n"), true
			}
		}
	}
	return "", "", false
}

func trimLeadingMarker(runs []Run, drop int) []Run {
	var out []Run
	rem := drop
	for _, r := range runs {
		if rem >= len(r.Text) {
			rem -= len(r.Text)
			continue
		}
		text := r.Text[rem:]
		rem = 0
		if len(out) == 0 {
			text = strings.TrimLeft(text, " \n")
		}
		if text != "" {
			out = append(out, Run{Text: text, Marks: r.Marks})
		}
	}
	return out
}

func isTaskList(list *ast.List) bool {
	if list.FirstChild() == nil {
		return false
	}
	for item := list.FirstChild(); item != nil; item = item.NextSibling() {
		if !itemHasTaskCheckbox(item) {
			return false
		}
	}
	return true
}

func itemHasTaskCheckbox(item ast.Node) bool {
	first := item.FirstChild()
	if first == nil {
		return false
	}
	_, ok := first.FirstChild().(*extast.TaskCheckBox)
	return ok
}

func (m *mdImporter) convertTodoItem(item ast.Node, path string) Block {
	checked := false
	var runs []Run
	var kids []Block
	kidIdx := 0
	for child := item.FirstChild(); child != nil; child = child.NextSibling() {
		if kidIdx == 0 && (child.Kind() == ast.KindParagraph || child.Kind() == ast.KindTextBlock) {
			if cb, ok := child.FirstChild().(*extast.TaskCheckBox); ok {
				checked = cb.IsChecked
			}
			runs = trimLeadingSpace(m.collectRuns(child, nil))
			kidIdx++
			continue
		}
		kids = append(kids, m.convertNode(child, path+"."+strconv.Itoa(kidIdx))...)
		kidIdx++
	}
	return Block{
		ID:    m.nextID(path),
		T:     BlockTodo,
		Attrs: map[string]json.RawMessage{"checked": mustRawJSON(checked)},
		C:     runs,
		Kids:  kids,
	}
}

func (m *mdImporter) convertListItem(item ast.Node, path string) Block {
	var runs []Run
	var kids []Block
	kidIdx := 0
	for child := item.FirstChild(); child != nil; child = child.NextSibling() {
		if kidIdx == 0 && (child.Kind() == ast.KindParagraph || child.Kind() == ast.KindTextBlock) {
			runs = m.collectRuns(child, nil)
			kidIdx++
			continue
		}
		kids = append(kids, m.convertNode(child, path+"."+strconv.Itoa(kidIdx))...)
		kidIdx++
	}
	return Block{
		ID:   m.nextID(path),
		T:    BlockListItem,
		C:    runs,
		Kids: kids,
	}
}

func (m *mdImporter) convertTable(tbl *extast.Table, path string) Block {
	colCount := len(tbl.Alignments)
	if colCount == 0 {
		for row := tbl.FirstChild(); row != nil; row = row.NextSibling() {
			n := row.ChildCount()
			if n > colCount {
				colCount = n
			}
		}
	}
	colOrder := make([]string, colCount)
	cols := make(map[string]map[string]any, colCount)
	widths := equalWidths(colCount)
	for i := range colCount {
		cid := fmt.Sprintf("c%d", i+1)
		colOrder[i] = cid
		colAttr := map[string]any{"w": widths[i]}
		if i < len(tbl.Alignments) {
			switch tbl.Alignments[i] {
			case extast.AlignLeft:
				colAttr["align"] = "left"
			case extast.AlignCenter:
				colAttr["align"] = "center"
			case extast.AlignRight:
				colAttr["align"] = "right"
			}
		}
		cols[cid] = colAttr
	}

	var rows []Block
	rowIdx := 0
	for row := tbl.FirstChild(); row != nil; row = row.NextSibling() {
		rowPath := path + ".r" + strconv.Itoa(rowIdx)
		var rowAttrs map[string]json.RawMessage
		if _, isHeader := row.(*extast.TableHeader); isHeader {
			rowAttrs = map[string]json.RawMessage{"header": mustRawJSON(true)}
		}
		var cells []Block
		colIdx := 0
		for cell := row.FirstChild(); cell != nil; cell = cell.NextSibling() {
			cid := fmt.Sprintf("c%d", colIdx+1)
			if colIdx < len(colOrder) {
				cid = colOrder[colIdx]
			}
			cellPath := rowPath + ".c" + strconv.Itoa(colIdx)
			cells = append(cells, Block{
				ID:    m.nextID(cellPath),
				T:     BlockTableCell,
				Attrs: map[string]json.RawMessage{"col": mustRawJSON(cid)},
				C:     m.collectRuns(cell, nil),
			})
			colIdx++
		}
		rows = append(rows, Block{
			ID:    m.nextID(rowPath),
			T:     BlockTableRow,
			Attrs: rowAttrs,
			Kids:  cells,
		})
		rowIdx++
	}

	return Block{
		ID: m.nextID(path),
		T:  BlockTable,
		Attrs: map[string]json.RawMessage{
			"col_order": mustRawJSON(colOrder),
			"cols":      mustRawJSON(cols),
		},
		Kids: rows,
	}
}

func equalWidths(n int) []int {
	if n <= 0 {
		return nil
	}
	widths := make([]int, n)
	base := 100 / n
	rem := 100 % n
	for i := range n {
		widths[i] = base
		if i < rem {
			widths[i]++
		}
	}
	return widths
}

func singleImageParagraph(p *ast.Paragraph) (*ast.Image, bool) {
	if p.ChildCount() != 1 {
		return nil, false
	}
	img, ok := p.FirstChild().(*ast.Image)
	return img, ok
}

func (m *mdImporter) rawLinesText(n ast.Node) string {
	lines := n.Lines()
	var b strings.Builder
	for i := range lines.Len() {
		seg := lines.At(i)
		b.Write(seg.Value(m.src))
	}
	return b.String()
}

func (m *mdImporter) linesText(n ast.Node) string {
	return strings.TrimSuffix(m.rawLinesText(n), "\n")
}

func unescapeMarkdownText(src []byte) string {
	if !bytes.ContainsAny(src, `\&`) {
		return string(src)
	}
	var b strings.Builder
	b.Grow(len(src))
	for i := 0; i < len(src); {
		if src[i] == '\\' && i+1 < len(src) && util.IsPunct(src[i+1]) {
			b.WriteByte(src[i+1])
			i += 2
			continue
		}
		if src[i] == '&' {
			if resolved, consumed := resolveHTMLEntity(src[i:]); consumed > 0 {
				b.Write(resolved)
				i += consumed
				continue
			}
		}
		b.WriteByte(src[i])
		i++
	}
	return b.String()
}

func resolveHTMLEntity(s []byte) ([]byte, int) {
	if len(s) < 3 || s[0] != '&' {
		return nil, 0
	}
	limit := min(len(s), 36)
	semi := bytes.IndexByte(s[1:limit], ';')
	if semi < 0 {
		return nil, 0
	}
	semi++
	body := s[1:semi]
	if len(body) == 0 {
		return nil, 0
	}
	if body[0] == '#' {
		if len(body) < 2 {
			return nil, 0
		}
		var (
			val uint64
			err error
		)
		if body[1] == 'x' || body[1] == 'X' {
			hexDigits := body[2:]
			if len(hexDigits) == 0 || len(hexDigits) > 6 {
				return nil, 0
			}
			for _, d := range hexDigits {
				if !((d >= '0' && d <= '9') || (d >= 'a' && d <= 'f') || (d >= 'A' && d <= 'F')) {
					return nil, 0
				}
			}
			val, err = strconv.ParseUint(string(hexDigits), 16, 32)
		} else {
			decDigits := body[1:]
			if len(decDigits) == 0 || len(decDigits) > 7 {
				return nil, 0
			}
			for _, d := range decDigits {
				if d < '0' || d > '9' {
					return nil, 0
				}
			}
			val, err = strconv.ParseUint(string(decDigits), 10, 32)
		}
		if err != nil {
			return nil, 0
		}
		r := rune(val)
		if r == 0 || r > utf8.MaxRune || (r >= 0xD800 && r <= 0xDFFF) {
			r = utf8.RuneError
		}
		var encoded [utf8.UTFMax]byte
		n := utf8.EncodeRune(encoded[:], r)
		return encoded[:n], semi + 1
	}
	for i, ch := range body {
		isLetter := (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z')
		isDigit := ch >= '0' && ch <= '9'
		if (i == 0 && !isLetter) || (!isLetter && !isDigit) {
			return nil, 0
		}
	}
	ent, ok := util.LookUpHTML5EntityByName(string(body))
	if !ok {
		return nil, 0
	}
	return ent.Characters, semi + 1
}

func (m *mdImporter) collectRuns(n ast.Node, marks []Mark) []Run {
	var runs []Run
	m.walkInline(n, marks, &runs)
	return coalesceRuns(runs)
}

func (m *mdImporter) walkInline(parent ast.Node, marks []Mark, out *[]Run) {
	for child := parent.FirstChild(); child != nil; child = child.NextSibling() {
		switch c := child.(type) {
		case *extast.TaskCheckBox:
			continue
		case *ast.Text:
			seg := c.Segment
			raw := seg.Value(m.src)
			val := string(raw)
			if !c.IsRaw() {
				val = unescapeMarkdownText(raw)
			}
			if val != "" {
				*out = append(*out, Run{Text: val, Marks: cloneMarks(marks)})
			}
			if c.HardLineBreak() {
				*out = append(*out, Run{Text: "\n", Marks: cloneMarks(marks)})
			} else if c.SoftLineBreak() {
				*out = append(*out, Run{Text: " ", Marks: cloneMarks(marks)})
			}
		case *ast.String:
			if len(c.Value) > 0 {
				val := string(c.Value)
				if !c.IsRaw() && !c.IsCode() {
					val = unescapeMarkdownText(c.Value)
				}
				*out = append(*out, Run{Text: val, Marks: cloneMarks(marks)})
			}
		case *ast.CodeSpan:
			var code strings.Builder
			for gc := c.FirstChild(); gc != nil; gc = gc.NextSibling() {
				if t, ok := gc.(*ast.Text); ok {
					code.Write(t.Segment.Value(m.src))
				}
			}
			next := appendMark(marks, Mark{Tag: MarkCode})
			*out = append(*out, Run{Text: code.String(), Marks: next})
		case *ast.Emphasis:
			tag := MarkItalic
			if c.Level == 2 {
				tag = MarkBold
			}
			m.walkInline(c, appendMark(marks, Mark{Tag: tag}), out)
		case *extast.Strikethrough:
			m.walkInline(c, appendMark(marks, Mark{Tag: MarkStrike}), out)
		case *ast.Link:
			next := appendMark(marks, Mark{
				Tag:  MarkLink,
				Args: []json.RawMessage{mustRawJSON(string(c.Destination))},
			})
			m.walkInline(c, next, out)
		case *ast.AutoLink:
			url := string(c.URL(m.src))
			label := string(c.Label(m.src))
			next := appendMark(marks, Mark{
				Tag:  MarkLink,
				Args: []json.RawMessage{mustRawJSON(url)},
			})
			*out = append(*out, Run{Text: label, Marks: next})
		case *ast.Image:
			alt := strings.TrimSpace(RunsPlainText(m.collectRuns(c, nil)))
			if alt == "" {
				alt = string(c.Destination)
			}
			next := appendMark(marks, Mark{
				Tag:  MarkLink,
				Args: []json.RawMessage{mustRawJSON(string(c.Destination))},
			})
			*out = append(*out, Run{Text: alt, Marks: next})
		case *ast.RawHTML:
			var htmlBuf strings.Builder
			for i := range c.Segments.Len() {
				seg := c.Segments.At(i)
				htmlBuf.Write(seg.Value(m.src))
			}
			raw := htmlBuf.String()
			if brTagRE().MatchString(strings.TrimSpace(raw)) {
				*out = append(*out, Run{Text: "\n", Marks: cloneMarks(marks)})
			} else if raw != "" {
				*out = append(*out, Run{Text: raw, Marks: cloneMarks(marks)})
			}
		default:
			m.walkInline(child, marks, out)
		}
	}
}

func appendMark(base []Mark, extra Mark) []Mark {
	next := make([]Mark, len(base)+1)
	copy(next, base)
	next[len(base)] = extra
	return next
}

func cloneMarks(marks []Mark) []Mark {
	if len(marks) == 0 {
		return nil
	}
	cp := make([]Mark, len(marks))
	copy(cp, marks)
	return cp
}

func coalesceRuns(runs []Run) []Run {
	if len(runs) == 0 {
		return nil
	}
	var out []Run
	var text strings.Builder
	settle := func() {
		if len(out) > 0 {
			out[len(out)-1].Text = text.String()
		}
	}
	for _, r := range runs {
		if r.Text == "" {
			continue
		}
		if len(out) > 0 && marksEqual(out[len(out)-1].Marks, r.Marks) {
			text.WriteString(r.Text)
			continue
		}
		settle()
		text.Reset()
		text.WriteString(r.Text)
		out = append(out, r)
	}
	settle()
	return out
}

func marksEqual(a, b []Mark) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i].Tag != b[i].Tag || len(a[i].Args) != len(b[i].Args) {
			return false
		}
		for j := range a[i].Args {
			if string(a[i].Args[j]) != string(b[i].Args[j]) {
				return false
			}
		}
	}
	return true
}

func trimLeadingSpace(runs []Run) []Run {
	for i := range runs {
		trimmed := strings.TrimLeft(runs[i].Text, " \t")
		if trimmed != "" {
			out := append([]Run(nil), runs[i:]...)
			out[0].Text = trimmed
			return out
		}
	}
	return nil
}

func nonEmptyPlainRun(s string) []Run {
	if s == "" {
		return nil
	}
	return []Run{{Text: s}}
}

func ExportMarkdown(doc Doc) string {
	fm := frontmatterOf(doc)
	parts := exportBlocks(doc.Blocks, 0)
	if len(parts) == 0 {
		return fm
	}
	return fm + strings.Join(parts, "\n\n") + "\n"
}

const extraFrontmatter = "frontmatter"

func frontmatterOf(doc Doc) string {
	raw, ok := doc.Extra[extraFrontmatter]
	if !ok {
		return ""
	}
	var fm string
	if json.Unmarshal(raw, &fm) != nil {
		return ""
	}
	return fm
}

func splitLeadingFrontmatter(s string) (prefix, body string, ok bool) {
	nl := strings.IndexByte(s, '\n')
	if nl < 0 {
		return "", s, false
	}
	if strings.TrimRight(s[:nl], "\r") != "---" {
		return "", s, false
	}
	afterOpen := nl + 1
	for off := afterOpen; off <= len(s); {
		var (
			line string
			next int
		)
		if end := strings.IndexByte(s[off:], '\n'); end < 0 {
			line, next = s[off:], len(s)
		} else {
			line, next = s[off:off+end], off+end+1
		}
		if strings.TrimRight(line, "\r") == "---" {
			fmContent := s[afterOpen:off]
			if !looksLikeYAMLFrontmatter(fmContent) {
				return "", s, false
			}
			bodyStart := next
			for bodyStart < len(s) {
				lineEnd := strings.IndexByte(s[bodyStart:], '\n')
				var restLine string
				var afterLine int
				if lineEnd < 0 {
					restLine, afterLine = s[bodyStart:], len(s)
				} else {
					restLine, afterLine = s[bodyStart:bodyStart+lineEnd], bodyStart+lineEnd+1
				}
				if strings.TrimSpace(restLine) != "" {
					break
				}
				bodyStart = afterLine
			}
			return s[:bodyStart], s[bodyStart:], true
		}
		if next == len(s) {
			break
		}
		off = next
	}
	return "", s, false
}

func looksLikeYAMLFrontmatter(fm string) bool {
	if strings.TrimSpace(fm) == "" {
		return true
	}
	hasKey := false
	for line := range strings.SplitSeq(fm, "\n") {
		line = strings.TrimRight(line, "\r")
		if strings.TrimSpace(line) == "" {
			continue
		}
		if line[0] == ' ' || line[0] == '\t' || strings.HasPrefix(line, "#") {
			continue
		}
		colon := strings.IndexByte(line, ':')
		if colon <= 0 {
			return false
		}
		key := line[:colon]
		for i := range len(key) {
			c := key[i]
			if !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-' || c == '.') {
				return false
			}
		}
		if colon+1 < len(line) && line[colon+1] != ' ' && line[colon+1] != '\t' {
			return false
		}
		hasKey = true
	}
	return hasKey
}

func exportBlocks(blocks []Block, indentCols int) []string {
	var parts []string
	for i := 0; i < len(blocks); i++ {
		blk := blocks[i]
		if blk.T == BlockTodo {
			var group []string
			for i < len(blocks) && blocks[i].T == BlockTodo {
				group = append(group, exportTodo(blocks[i], indentCols))
				i++
			}
			i--
			parts = append(parts, strings.Join(group, "\n"))
			continue
		}
		if rendered := exportBlock(blk, indentCols); rendered != "" {
			parts = append(parts, rendered)
		}
	}
	return parts
}

func exportBlock(blk Block, indentCols int) string {
	switch blk.T {
	case BlockHeading1:
		return "# " + exportSingleLineRuns(blk.C)
	case BlockHeading2:
		return "## " + exportSingleLineRuns(blk.C)
	case BlockHeading3:
		level := 3
		if n, ok := blk.AttrInt("level"); ok && n >= 4 && n <= 6 {
			level = n
		}
		return strings.Repeat("#", level) + " " + exportSingleLineRuns(blk.C)
	case BlockParagraph:
		return exportProseRuns(blk.C, "")
	case BlockDivider:
		return "---"
	case BlockCode:
		lang, _ := blk.AttrString("lang")
		return exportFencedCode(lang, RunsPlainText(blk.C))
	case BlockMermaid:
		return exportFencedCode("mermaid", RunsPlainText(blk.C))
	case BlockImage:
		src, _ := blk.AttrString("src")
		alt, _ := blk.AttrString("alt")
		return fmt.Sprintf("![%s](%s)", escapeMarkdownAlt(alt), src)
	case BlockRawMD:
		return RunsPlainText(blk.C)
	case BlockQuote:
		return prefixBlockquote(strings.Join(exportBlocks(blk.Kids, 0), "\n\n"))
	case BlockCallout:
		tone, _ := blk.AttrString("tone")
		tag := calloutAlertTag(tone)
		inner := strings.Join(exportBlocks(blk.Kids, 0), "\n\n")
		if inner == "" {
			return "> " + tag
		}
		return "> " + tag + "\n" + prefixBlockquote(inner)
	case BlockToggle:
		summary := exportSingleLineRuns(blk.C)
		inner := strings.Join(exportBlocks(blk.Kids, 0), "\n\n")
		if summary == "" {
			return inner
		}
		if inner == "" {
			return "**" + summary + "**"
		}
		return "**" + summary + "**\n\n" + inner
	case BlockBullet:
		return exportList(blk.Kids, false, 1, indentCols)
	case BlockOrdered:
		start := 1
		if n, ok := blk.AttrInt("start"); ok && n > 0 {
			start = n
		}
		return exportList(blk.Kids, true, start, indentCols)
	case BlockTodo:
		return exportTodo(blk, indentCols)
	case BlockTable:
		return exportTable(blk)
	case BlockColumns:
		var colParts []string
		for _, col := range blk.Kids {
			if col.T == BlockColumn {
				colParts = append(colParts, exportBlocks(col.Kids, 0)...)
			} else if rendered := exportBlock(col, 0); rendered != "" {
				colParts = append(colParts, rendered)
			}
		}
		return strings.Join(colParts, "\n\n")
	case BlockColumn:
		return strings.Join(exportBlocks(blk.Kids, 0), "\n\n")
	default:
		var fallback []string
		if text := exportProseRuns(blk.C, ""); text != "" {
			fallback = append(fallback, text)
		}
		fallback = append(fallback, exportBlocks(blk.Kids, indentCols)...)
		return strings.Join(fallback, "\n\n")
	}
}

func exportTodo(blk Block, indentCols int) string {
	checked, _ := blk.AttrBool("checked")
	mark := " "
	if checked {
		mark = "x"
	}
	indent := strings.Repeat(" ", indentCols)
	childCols := indentCols + 2
	line := indent + "- [" + mark + "] " + exportProseRuns(blk.C, strings.Repeat(" ", childCols))
	if len(blk.Kids) == 0 {
		return line
	}
	nested := exportNestedListKids(blk.Kids, childCols)
	if nested == "" {
		return line
	}
	return line + "\n" + nested
}

func exportList(items []Block, ordered bool, start, indentCols int) string {
	indent := strings.Repeat(" ", indentCols)
	var lines []string
	num := start
	for _, item := range items {
		if item.T == BlockTodo {
			lines = append(lines, exportTodo(item, indentCols))
			continue
		}
		prefix := "- "
		if ordered {
			prefix = fmt.Sprintf("%d. ", num)
			num++
		}
		childCols := indentCols + len(prefix)
		line := indent + prefix + exportProseRuns(item.C, strings.Repeat(" ", childCols))
		if len(item.Kids) > 0 {
			if nested := exportNestedListKids(item.Kids, childCols); nested != "" {
				line += "\n" + nested
			}
		}
		lines = append(lines, line)
	}
	return strings.Join(lines, "\n")
}

func exportNestedListKids(kids []Block, indentCols int) string {
	var lines []string
	indent := strings.Repeat(" ", indentCols)
	for _, kid := range kids {
		switch kid.T {
		case BlockBullet, BlockOrdered, BlockTodo:
			if rendered := exportBlock(kid, indentCols); rendered != "" {
				lines = append(lines, rendered)
			}
		default:
			if rendered := exportBlock(kid, 0); rendered != "" {
				for l := range strings.SplitSeq(rendered, "\n") {
					lines = append(lines, indent+l)
				}
			}
		}
	}
	return strings.Join(lines, "\n")
}

func exportTable(tbl Block) string {
	if len(tbl.Kids) == 0 {
		return ""
	}
	colOrder, _ := tbl.AttrStringSlice("col_order")
	if len(colOrder) == 0 {
		for _, cell := range tbl.Kids[0].Kids {
			cid, _ := cell.AttrString("col")
			if cid == "" {
				cid = fmt.Sprintf("c%d", len(colOrder)+1)
			}
			colOrder = append(colOrder, cid)
		}
	}
	if len(colOrder) == 0 {
		return ""
	}

	aligns := make(map[string]string, len(colOrder))
	if colsRaw, ok := tbl.Attrs["cols"]; ok {
		var cols map[string]struct {
			Align string `json:"align"`
		}
		if json.Unmarshal(colsRaw, &cols) == nil {
			for k, v := range cols {
				aligns[k] = v.Align
			}
		}
	}

	formatRow := func(row Block) string {
		byCol := make(map[string]string, len(row.Kids))
		for idx, cell := range row.Kids {
			cid, _ := cell.AttrString("col")
			if cid == "" && idx < len(colOrder) {
				cid = colOrder[idx]
			}
			byCol[cid] = formatTableCell(cell.C)
		}
		cells := make([]string, len(colOrder))
		for i, cid := range colOrder {
			cells[i] = byCol[cid]
		}
		return "| " + strings.Join(cells, " | ") + " |"
	}

	sepCells := make([]string, len(colOrder))
	for i, cid := range colOrder {
		switch aligns[cid] {
		case "center":
			sepCells[i] = ":---:"
		case "right":
			sepCells[i] = "---:"
		default:
			sepCells[i] = "---"
		}
	}
	sepRow := "| " + strings.Join(sepCells, " | ") + " |"

	var lines []string
	first := tbl.Kids[0]
	isHeader, _ := first.AttrBool("header")
	if isHeader {
		lines = append(lines, formatRow(first), sepRow)
		for _, row := range tbl.Kids[1:] {
			lines = append(lines, formatRow(row))
		}
	} else {
		emptyHeader := make([]string, len(colOrder))
		lines = append(lines, "| "+strings.Join(emptyHeader, " | ")+" |", sepRow)
		for _, row := range tbl.Kids {
			lines = append(lines, formatRow(row))
		}
	}
	return strings.Join(lines, "\n")
}

func formatTableCell(runs []Run) string {
	rendered := exportRunsWithBreak(runs, "\n")
	rendered = strings.ReplaceAll(rendered, "|", `\|`)
	rendered = strings.ReplaceAll(rendered, "\n", "<br>")
	return rendered
}

func exportFencedCode(lang, code string) string {
	fenceLen := 3
	run := 0
	for i := range len(code) {
		if code[i] == '`' {
			run++
			if run >= fenceLen {
				fenceLen = run + 1
			}
		} else {
			run = 0
		}
	}
	fence := strings.Repeat("`", fenceLen)
	if code == "" {
		return fence + lang + "\n" + fence
	}
	return fence + lang + "\n" + code + "\n" + fence
}

func calloutAlertTag(tone string) string {
	switch strings.ToLower(tone) {
	case "warning":
		return "[!WARNING]"
	case "tip":
		return "[!TIP]"
	case "important":
		return "[!IMPORTANT]"
	case "caution", "danger", "error":
		return "[!CAUTION]"
	default:
		return "[!NOTE]"
	}
}

func prefixBlockquote(s string) string {
	if s == "" {
		return ">"
	}
	lines := strings.Split(s, "\n")
	for i, l := range lines {
		if l == "" {
			lines[i] = ">"
		} else {
			lines[i] = "> " + l
		}
	}
	return strings.Join(lines, "\n")
}

func exportProseRuns(runs []Run, contIndent string) string {
	return exportRunsWithBreak(runs, "\\\n"+contIndent)
}

func exportSingleLineRuns(runs []Run) string {
	return exportRunsWithBreak(runs, "<br>")
}

type styledExportRun struct {
	text      string
	hasCode   bool
	hasBold   bool
	hasItalic bool
	hasStrike bool
	linkHref  string
}

func parseStyledRun(r Run) styledExportRun {
	sr := styledExportRun{text: r.Text}
	for _, m := range r.Marks {
		switch m.Tag {
		case MarkCode:
			sr.hasCode = true
		case MarkBold:
			sr.hasBold = true
		case MarkItalic:
			sr.hasItalic = true
		case MarkStrike:
			sr.hasStrike = true
		case MarkLink:
			if len(m.Args) > 0 {
				var href string
				if json.Unmarshal(m.Args[0], &href) == nil && href != "" {
					sr.linkHref = href
				}
			}
		case MarkSeed:
			if len(m.Args) > 0 && sr.linkHref == "" {
				var id string
				if json.Unmarshal(m.Args[0], &id) == nil && id != "" {
					sr.linkHref = "attn://seed/" + id
				}
			}
		case MarkDoc:
			if len(m.Args) > 0 && sr.linkHref == "" {
				var p string
				if json.Unmarshal(m.Args[0], &p) == nil && p != "" {
					sr.linkHref = p
				}
			}
		}
	}
	return sr
}

type runGroupSpan struct {
	start    int
	end      int
	firstRun int
	lastRun  int
	md       string
}

func exportRunGroupSpans(runs []Run, lineBreak string, escapePipe bool) []runGroupSpan {
	if len(runs) == 0 {
		return nil
	}
	styled := make([]styledExportRun, len(runs))
	for i, r := range runs {
		styled[i] = parseStyledRun(r)
	}
	var spans []runGroupSpan
	pos := 0
	for i := 0; i < len(styled); {
		seg, step := exportStyledRunStep(styled, i, lineBreak)
		if escapePipe {
			seg = strings.ReplaceAll(seg, "|", `\|`)
		}
		spans = append(spans, runGroupSpan{
			start:    pos,
			end:      pos + len(seg),
			firstRun: i,
			lastRun:  i + step - 1,
			md:       seg,
		})
		pos += len(seg)
		i += step
	}
	return spans
}

func exportRunsWithBreak(runs []Run, lineBreak string) string {
	if len(runs) == 0 {
		return ""
	}
	styled := make([]styledExportRun, len(runs))
	for i, r := range runs {
		styled[i] = parseStyledRun(r)
	}
	return exportStyledRunGroup(styled, lineBreak)
}

func exportStyledRunGroup(runs []styledExportRun, lineBreak string) string {
	var b strings.Builder
	for i := 0; i < len(runs); {
		seg, step := exportStyledRunStep(runs, i, lineBreak)
		b.WriteString(seg)
		i += step
	}
	return b.String()
}

func exportStyledRunStep(runs []styledExportRun, i int, lineBreak string) (string, int) {
	r := runs[i]
	bestKind := 0
	bestSpan := 0
	if r.linkHref != "" {
		end := i + 1
		for end < len(runs) && runs[end].linkHref == r.linkHref {
			end++
		}
		if end-i > bestSpan {
			bestSpan = end - i
			bestKind = 1
		}
	}
	if r.hasStrike {
		end := i + 1
		for end < len(runs) && runs[end].hasStrike {
			end++
		}
		if end-i > bestSpan {
			bestSpan = end - i
			bestKind = 2
		}
	}
	if r.hasBold {
		end := i + 1
		for end < len(runs) && runs[end].hasBold {
			end++
		}
		if end-i > bestSpan {
			bestSpan = end - i
			bestKind = 3
		}
	}
	if r.hasItalic {
		end := i + 1
		for end < len(runs) && runs[end].hasItalic {
			end++
		}
		if end-i > bestSpan {
			bestSpan = end - i
			bestKind = 4
		}
	}

	if bestKind == 0 {
		if r.hasCode {
			return wrapCodeSpan(strings.ReplaceAll(r.text, "\n", " ")), 1
		}
		return strings.ReplaceAll(r.text, "\n", lineBreak), 1
	}

	sub := make([]styledExportRun, bestSpan)
	copy(sub, runs[i:i+bestSpan])
	for k := range sub {
		switch bestKind {
		case 1:
			sub[k].linkHref = ""
		case 2:
			sub[k].hasStrike = false
		case 3:
			sub[k].hasBold = false
		case 4:
			sub[k].hasItalic = false
		}
	}
	inner := exportStyledRunGroup(sub, lineBreak)
	switch bestKind {
	case 1:
		return fmt.Sprintf("[%s](%s)", inner, r.linkHref), bestSpan
	case 2:
		return wrapInlineDelimiter(inner, "~~"), bestSpan
	case 3:
		return wrapInlineDelimiter(inner, "**"), bestSpan
	default:
		return wrapInlineDelimiter(inner, "*"), bestSpan
	}
}

func wrapInlineDelimiter(s, delim string) string {
	leadEnd := 0
	for leadEnd < len(s) && (s[leadEnd] == ' ' || s[leadEnd] == '\t') {
		leadEnd++
	}
	trailStart := len(s)
	for trailStart > leadEnd && (s[trailStart-1] == ' ' || s[trailStart-1] == '\t') {
		trailStart--
	}
	if leadEnd == trailStart {
		return s
	}
	return s[:leadEnd] + delim + s[leadEnd:trailStart] + delim + s[trailStart:]
}

func wrapCodeSpan(s string) string {
	ticks := 1
	run := 0
	for i := range len(s) {
		if s[i] == '`' {
			run++
			if run >= ticks {
				ticks = run + 1
			}
		} else {
			run = 0
		}
	}
	delim := strings.Repeat("`", ticks)
	if strings.HasPrefix(s, "`") || strings.HasSuffix(s, "`") || (strings.HasPrefix(s, " ") && strings.HasSuffix(s, " ") && strings.Trim(s, " ") != "") {
		return delim + " " + s + " " + delim
	}
	return delim + s + delim
}

func escapeMarkdownAlt(s string) string {
	s = strings.ReplaceAll(s, `\`, `\\`)
	s = strings.ReplaceAll(s, "[", `\[`)
	s = strings.ReplaceAll(s, "]", `\]`)
	return s
}
