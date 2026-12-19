package attndoc

import (
	"bytes"
	"regexp"
	"sync"

	gast "github.com/yuin/goldmark/ast"
	extast "github.com/yuin/goldmark/extension/ast"
	"github.com/yuin/goldmark/parser"
	"github.com/yuin/goldmark/text"
	"github.com/yuin/goldmark/util"
)

var (
	gfmParserOnce  sync.Once
	gfmParserVal   parser.Parser
	gfmURLOnce     sync.Once
	gfmURLRE       *regexp.Regexp
	gfmWWWURLRE    *regexp.Regexp
	gfmEscapedPipe = parser.NewContextKey()
)

func gfmParser() parser.Parser {
	gfmParserOnce.Do(func() {
		gfmParserVal = parser.NewParser(
			parser.WithBlockParsers(parser.DefaultBlockParsers()...),
			parser.WithInlineParsers(append(
				parser.DefaultInlineParsers(),
				util.Prioritized(&gfmTaskCheckBoxParser{}, 0),
				util.Prioritized(&gfmStrikethroughParser{}, 500),
				util.Prioritized(&gfmLinkifyParser{}, 999),
			)...),
			parser.WithParagraphTransformers(append(
				parser.DefaultParagraphTransformers(),
				util.Prioritized(&gfmTableParagraphTransformer{}, 200),
			)...),
			parser.WithASTTransformers(
				util.Prioritized(&gfmTableASTTransformer{}, 0),
			),
		)
	})
	return gfmParserVal
}

func gfmURLRegexps() (*regexp.Regexp, *regexp.Regexp) {
	gfmURLOnce.Do(func() {
		gfmURLRE = regexp.MustCompile(`^(?:http|https|ftp)://[-a-zA-Z0-9@:%._\+~#=]{1,256}\.[a-z]+(?::\d+)?(?:[/#?][-a-zA-Z0-9@:%_+.~#$!?&/=\(\);,'">\^{}\[\]` + "`" + `]*)?`)
		gfmWWWURLRE = regexp.MustCompile(`^www\.[-a-zA-Z0-9@:%._\+~#=]{1,256}\.[a-z]+(?:[/#?][-a-zA-Z0-9@:%_\+.~#!?&/=\(\);,'">\^{}\[\]` + "`" + `]*)?`)
	})
	return gfmURLRE, gfmWWWURLRE
}

type gfmEscapedPipeCell struct {
	cell        *extast.TableCell
	pos         []int
	transformed bool
}

type gfmTableParagraphTransformer struct{}

func isGFMTableDelim(bs []byte) bool {
	if w, _ := util.IndentWidth(bs, 0); w > 3 {
		return false
	}
	allSep := true
	for _, b := range bs {
		if b != '-' {
			allSep = false
		}
		if !(util.IsSpace(b) || b == '-' || b == '|' || b == ':') {
			return false
		}
	}
	return !allSep
}

func parseGFMTableDelimCell(col []byte) (extast.Alignment, bool) {
	trimmed := bytes.TrimSpace(col)
	if len(trimmed) == 0 {
		return extast.AlignNone, false
	}
	left := trimmed[0] == ':'
	if left {
		trimmed = trimmed[1:]
	}
	right := len(trimmed) > 0 && trimmed[len(trimmed)-1] == ':'
	if right {
		trimmed = trimmed[:len(trimmed)-1]
	}
	if len(trimmed) == 0 {
		return extast.AlignNone, false
	}
	for _, b := range trimmed {
		if b != '-' {
			return extast.AlignNone, false
		}
	}
	switch {
	case left && right:
		return extast.AlignCenter, true
	case left:
		return extast.AlignLeft, true
	case right:
		return extast.AlignRight, true
	default:
		return extast.AlignNone, true
	}
}

func (t *gfmTableParagraphTransformer) Transform(node *gast.Paragraph, reader text.Reader, pc parser.Context) {
	ppos := node.Pos()
	lines := node.Lines()
	if lines.Len() < 2 {
		return
	}
	for i := 1; i < lines.Len(); i++ {
		alignments := t.parseDelimiter(lines.At(i), reader)
		if alignments == nil {
			continue
		}
		header := t.parseRow(lines.At(i-1), alignments, true, reader, pc)
		if header == nil || len(alignments) != header.ChildCount() {
			return
		}
		table := extast.NewTable()
		table.Alignments = alignments
		table.SetPos(ppos)
		table.AppendChild(table, extast.NewTableHeader(header))
		for j := i + 1; j < lines.Len(); j++ {
			table.AppendChild(table, t.parseRow(lines.At(j), alignments, false, reader, pc))
		}
		node.Lines().SetSliced(0, i-1)
		node.Parent().InsertAfter(node.Parent(), node, table)
		if node.Lines().Len() == 0 {
			node.Parent().RemoveChild(node.Parent(), node)
		} else {
			last := node.Lines().At(i - 2)
			last.Stop--
			node.Lines().Set(i-2, last)
		}
	}
}

func (t *gfmTableParagraphTransformer) parseRow(segment text.Segment, alignments []extast.Alignment, isHeader bool, reader text.Reader, pc parser.Context) *extast.TableRow {
	npos := segment
	source := reader.Source()
	segment = segment.TrimLeftSpace(source)
	segment = segment.TrimRightSpace(source)
	line := segment.Value(source)
	pos := 0
	limit := len(line)
	row := extast.NewTableRow(alignments)
	row.SetPos(npos.Start)
	if len(line) > 0 && line[pos] == '|' {
		pos++
	}
	if len(line) > 0 && line[limit-1] == '|' {
		limit--
	}
	i := 0
	for ; pos < limit; i++ {
		alignment := extast.AlignNone
		if i >= len(alignments) {
			if !isHeader {
				return row
			}
		} else {
			alignment = alignments[i]
		}
		var escapedCell *gfmEscapedPipeCell
		cell := extast.NewTableCell()
		cell.SetPos(npos.Start + pos - npos.Padding)
		cell.Alignment = alignment
		hasBacktick := false
		closure := pos
		for ; closure < limit; closure++ {
			if line[closure] == '`' {
				hasBacktick = true
			}
			if line[closure] == '|' {
				if closure == 0 || line[closure-1] != '\\' {
					break
				}
				if hasBacktick {
					if escapedCell == nil {
						escapedCell = &gfmEscapedPipeCell{cell: cell}
						escapedList := pc.ComputeIfAbsent(gfmEscapedPipe, func() any {
							return []*gfmEscapedPipeCell{}
						}).([]*gfmEscapedPipeCell)
						escapedList = append(escapedList, escapedCell)
						pc.Set(gfmEscapedPipe, escapedList)
					}
					escapedCell.pos = append(escapedCell.pos, segment.Start+closure-1)
				}
			}
		}
		seg := text.NewSegment(segment.Start+pos, segment.Start+closure)
		seg = seg.TrimLeftSpace(source)
		seg = seg.TrimRightSpace(source)
		cell.Lines().Append(seg)
		row.AppendChild(row, cell)
		pos = closure + 1
	}
	for ; i < len(alignments); i++ {
		row.AppendChild(row, extast.NewTableCell())
	}
	return row
}

func (t *gfmTableParagraphTransformer) parseDelimiter(segment text.Segment, reader text.Reader) []extast.Alignment {
	line := segment.Value(reader.Source())
	if !isGFMTableDelim(line) {
		return nil
	}
	cols := bytes.Split(line, []byte{'|'})
	if util.IsBlank(cols[0]) {
		cols = cols[1:]
	}
	if len(cols) > 0 && util.IsBlank(cols[len(cols)-1]) {
		cols = cols[:len(cols)-1]
	}
	if len(cols) == 0 {
		return nil
	}
	alignments := make([]extast.Alignment, 0, len(cols))
	for _, col := range cols {
		align, ok := parseGFMTableDelimCell(col)
		if !ok {
			return nil
		}
		alignments = append(alignments, align)
	}
	return alignments
}

type gfmTableASTTransformer struct{}

func (a *gfmTableASTTransformer) Transform(_ *gast.Document, _ text.Reader, pc parser.Context) {
	lst := pc.Get(gfmEscapedPipe)
	if lst == nil {
		return
	}
	pc.Set(gfmEscapedPipe, nil)
	entries := lst.([]*gfmEscapedPipeCell)
	for _, v := range entries {
		if v.transformed {
			continue
		}
		_ = gast.Walk(v.cell, func(n gast.Node, entering bool) (gast.WalkStatus, error) {
			if !entering || n.Kind() != gast.KindCodeSpan {
				return gast.WalkContinue, nil
			}
			for c := n.FirstChild(); c != nil; {
				next := c.NextSibling()
				if c.Kind() != gast.KindText {
					c = next
					continue
				}
				parent := c.Parent()
				ts := &c.(*gast.Text).Segment
				cur := c
				for _, entry := range entries {
					for _, pos := range entry.pos {
						if ts.Start <= pos && pos < ts.Stop {
							segment := cur.(*gast.Text).Segment
							n1 := gast.NewRawTextSegment(segment.WithStop(pos))
							n2 := gast.NewRawTextSegment(segment.WithStart(pos + 1))
							parent.InsertAfter(parent, cur, n1)
							parent.InsertAfter(parent, n1, n2)
							parent.RemoveChild(parent, cur)
							cur = n2
							entry.transformed = true
						}
					}
				}
				c = next
			}
			return gast.WalkContinue, nil
		})
	}
}

type gfmTaskCheckBoxParser struct{}

func (p *gfmTaskCheckBoxParser) Trigger() []byte {
	return []byte{'['}
}

func (p *gfmTaskCheckBoxParser) Parse(parent gast.Node, block text.Reader, _ parser.Context) gast.Node {
	if parent.Parent() == nil || parent.Parent().FirstChild() != parent || parent.HasChildren() {
		return nil
	}
	if _, ok := parent.Parent().(*gast.ListItem); !ok {
		return nil
	}
	line, _ := block.PeekLine()
	if len(line) < 3 || line[0] != '[' || line[2] != ']' {
		return nil
	}
	val := line[1]
	if val != ' ' && val != '\t' && val != 'x' && val != 'X' {
		return nil
	}
	adv := 3
	for adv < len(line) && util.IsSpace(line[adv]) {
		adv++
	}
	block.Advance(adv)
	return extast.NewTaskCheckBox(val == 'x' || val == 'X')
}

func (p *gfmTaskCheckBoxParser) CloseBlock(gast.Node, parser.Context) {}

type gfmStrikethroughDelimiterProcessor struct{}

func (p *gfmStrikethroughDelimiterProcessor) IsDelimiter(b byte) bool {
	return b == '~'
}

func (p *gfmStrikethroughDelimiterProcessor) CanOpenCloser(opener, closer *parser.Delimiter) bool {
	return opener.Char == closer.Char
}

func (p *gfmStrikethroughDelimiterProcessor) OnMatch(int) gast.Node {
	return extast.NewStrikethrough()
}

var defaultGFMStrikethroughDelimiterProcessor = &gfmStrikethroughDelimiterProcessor{}

type gfmStrikethroughParser struct{}

func (p *gfmStrikethroughParser) Trigger() []byte {
	return []byte{'~'}
}

func (p *gfmStrikethroughParser) Parse(_ gast.Node, block text.Reader, pc parser.Context) gast.Node {
	before := block.PrecendingCharacter()
	line, segment := block.PeekLine()
	node := parser.ScanDelimiter(line, before, 1, defaultGFMStrikethroughDelimiterProcessor)
	if node == nil || node.OriginalLength > 2 || before == '~' {
		return nil
	}
	node.Segment = segment.WithStop(segment.Start + node.OriginalLength)
	block.Advance(node.OriginalLength)
	pc.PushDelimiter(node)
	return node
}

func (p *gfmStrikethroughParser) CloseBlock(gast.Node, parser.Context) {}

type gfmLinkifyParser struct{}

var (
	gfmProtoHTTP  = []byte("http:")
	gfmProtoHTTPS = []byte("https:")
	gfmProtoFTP   = []byte("ftp:")
	gfmDomainWWW  = []byte("www.")
)

func (p *gfmLinkifyParser) Trigger() []byte {
	return []byte{' ', '*', '_', '~', '('}
}

func (p *gfmLinkifyParser) Parse(parent gast.Node, block text.Reader, pc parser.Context) gast.Node {
	if pc.IsInLinkLabel() {
		return nil
	}
	line, segment := block.PeekLine()
	consumes := 0
	start := segment.Start
	c := line[0]
	if c == ' ' || c == '*' || c == '_' || c == '~' || c == '(' {
		consumes++
		start++
		line = line[1:]
	}

	var m []int
	var protocol []byte
	typ := gast.AutoLinkURL
	urlRE, wwwRE := gfmURLRegexps()
	if bytes.HasPrefix(line, gfmProtoHTTP) || bytes.HasPrefix(line, gfmProtoHTTPS) || bytes.HasPrefix(line, gfmProtoFTP) {
		m = urlRE.FindSubmatchIndex(line)
	}
	if m == nil && bytes.HasPrefix(line, gfmDomainWWW) {
		m = wwwRE.FindSubmatchIndex(line)
		protocol = []byte("http")
	}
	if m != nil && m[0] != 0 {
		m = nil
	}
	if m == nil {
		if len(line) > 0 && util.IsPunct(line[0]) {
			return nil
		}
		typ = gast.AutoLinkEmail
		stop := util.FindEmailIndex(line)
		if stop < 0 {
			return nil
		}
		at := bytes.IndexByte(line, '@')
		m = []int{0, stop, at, stop - 1}
		if bytes.IndexByte(line[m[2]:m[3]], '.') < 0 {
			return nil
		}
		if line[m[1]-1] == '.' {
			m[1]--
		}
		if m[1] < len(line) && (line[m[1]] == '-' || line[m[1]] == '_') {
			return nil
		}
	}
	if consumes != 0 {
		gast.MergeOrAppendTextSegment(parent, segment.WithStop(segment.Start+1))
	}
	i := m[1] - 1
	for ; i > 0; i-- {
		switch line[i] {
		case '?', '!', '.', ',', ':', '*', '_', '~':
		default:
			goto endfor
		}
	}
endfor:
	i++
	if line[i-1] == ')' {
		i -= max(0, bytes.Count(line[:i], []byte{')'})-bytes.Count(line[:i], []byte{'('}))
	} else if line[i-1] == ';' {
		j := i - 2
		for ; j >= m[0]; j-- {
			if util.IsAlphaNumeric(line[j]) {
				continue
			}
			break
		}
		if j != i-2 && line[j] == '&' {
			i = j
		}
	}
	consumes += i
	block.Advance(consumes)
	n := gast.NewTextSegment(text.NewSegment(start, start+i))
	link := gast.NewAutoLink(typ, n)
	link.Protocol = protocol
	return link
}

func (p *gfmLinkifyParser) CloseBlock(gast.Node, parser.Context) {}
