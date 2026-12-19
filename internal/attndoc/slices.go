package attndoc

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"

	"github.com/yuin/goldmark/ast"
	extast "github.com/yuin/goldmark/extension/ast"
	"github.com/yuin/goldmark/text"
)

const (
	SliceKindSep   = "sep"
	SliceKindBlock = "block"
)

type SourceSlice struct {
	Kind      string `json:"kind"`
	BlockID   string `json:"block_id,omitempty"`
	Start     int    `json:"start"`
	End       int    `json:"end"`
	BlockHash string `json:"block_hash,omitempty"`
}

func BlockCanonicalHash(b Block) string {
	raw, err := MarshalCanonical(Doc{V: SchemaVersion, Blocks: []Block{b}})
	if err != nil {
		return ""
	}
	return StampBytes(raw)
}

func ImportMarkdownWithSlices(src []byte) (Doc, []SourceSlice) {
	fm, bodyStr, hasFM := splitLeadingFrontmatter(string(src))
	fmLen := len(fm)
	body := []byte(bodyStr)
	sum := sha256.Sum256(body)
	seedHash := hex.EncodeToString(sum[:8])
	root := gfmParser().Parse(text.NewReader(body))

	imp := &mdImporter{
		src:      body,
		seedHash: seedHash,
	}

	var (
		blocks []Block
		slices []SourceSlice
		cursor int
		idx    int
	)
	if fmLen > 0 {
		slices = append(slices, SourceSlice{
			Kind:  SliceKindSep,
			Start: 0,
			End:   fmLen,
		})
	}

	appendBlockSlice := func(blk Block, start, end int) {
		blocks = append(blocks, blk)
		if start < cursor || end < start || end > len(body) {
			return
		}
		for start < end && (body[start] == '\n' || body[start] == '\r') {
			start++
		}
		if start > cursor {
			if len(slices) > 0 && slices[len(slices)-1].Kind == SliceKindSep && slices[len(slices)-1].End == fmLen+cursor {
				slices[len(slices)-1].End = fmLen + start
			} else {
				slices = append(slices, SourceSlice{
					Kind:  SliceKindSep,
					Start: fmLen + cursor,
					End:   fmLen + start,
				})
			}
		}
		slices = append(slices, SourceSlice{
			Kind:      SliceKindBlock,
			BlockID:   blk.ID,
			Start:     fmLen + start,
			End:       fmLen + end,
			BlockHash: BlockCanonicalHash(blk),
		})
		cursor = end
	}

	for n := root.FirstChild(); n != nil; n = n.NextSibling() {
		path := strconv.Itoa(idx)
		idx++

		if list, ok := n.(*ast.List); ok && !list.IsOrdered() && isTaskList(list) {
			itemIdx := 0
			for item := list.FirstChild(); item != nil; item = item.NextSibling() {
				itemPath := path + "." + strconv.Itoa(itemIdx)
				blk := imp.convertTodoItem(item, itemPath)
				start, end, okSpan := nodeByteSpan(body, item, cursor)
				if okSpan {
					appendBlockSlice(blk, start, end)
				} else {
					blocks = append(blocks, blk)
				}
				itemIdx++
			}
			continue
		}

		converted := imp.convertNode(n, path)
		if len(converted) == 0 {
			continue
		}
		if len(converted) == 1 {
			start, end, okSpan := nodeByteSpan(body, n, cursor)
			if okSpan {
				appendBlockSlice(converted[0], start, end)
			} else {
				blocks = append(blocks, converted[0])
			}
			continue
		}
		blocks = append(blocks, converted...)
	}

	if cursor < len(body) || len(slices) == 0 {
		if len(slices) > 0 && slices[len(slices)-1].Kind == SliceKindSep && slices[len(slices)-1].End == fmLen+cursor {
			slices[len(slices)-1].End = len(src)
		} else {
			slices = append(slices, SourceSlice{
				Kind:  SliceKindSep,
				Start: fmLen + cursor,
				End:   len(src),
			})
		}
	}

	doc := Doc{
		V:      SchemaVersion,
		Blocks: blocks,
	}
	if hasFM {
		doc.Extra = map[string]json.RawMessage{extraFrontmatter: mustRawJSON(fm)}
	}
	return doc, slices
}

func SlicesValid(base []byte, slices []SourceSlice) bool {
	if len(slices) == 0 {
		return false
	}
	pos := 0
	for _, s := range slices {
		if s.Start != pos || s.End < s.Start || s.End > len(base) {
			return false
		}
		if s.Kind != SliceKindSep && s.Kind != SliceKindBlock {
			return false
		}
		if s.Kind == SliceKindBlock && s.BlockID == "" {
			return false
		}
		pos = s.End
	}
	return pos == len(base)
}

func ExportWithSlices(doc Doc, base []byte, slices []SourceSlice) ([]byte, []SourceSlice, error) {
	if !SlicesValid(base, slices) {
		out, fresh := exportDocWithFreshSlices(doc, "\n", true)
		return out, fresh, nil
	}

	origBlocks := make([]SourceSlice, 0, len(slices))
	origIdxByID := make(map[string]int, len(slices))
	for i, s := range slices {
		if s.Kind == SliceKindBlock {
			origBlocks = append(origBlocks, s)
			origIdxByID[s.BlockID] = i
		}
	}

	if len(doc.Blocks) == len(origBlocks) {
		unchanged := true
		for i, blk := range doc.Blocks {
			if blk.ID != origBlocks[i].BlockID || BlockCanonicalHash(blk) != origBlocks[i].BlockHash {
				unchanged = false
				break
			}
		}
		if unchanged {
			outBytes := make([]byte, len(base))
			copy(outBytes, base)
			outSlices := make([]SourceSlice, len(slices))
			copy(outSlices, slices)
			return outBytes, outSlices, nil
		}
	}

	images := imageDestinations(base)

	eol := "\n"
	if bytes.Contains(base, []byte("\r\n")) {
		eol = "\r\n"
	}

	var (
		buf        bytes.Buffer
		nextSlices []SourceSlice
	)
	appendSep := func(raw []byte) {
		if len(raw) == 0 {
			return
		}
		start := buf.Len()
		buf.Write(raw)
		if len(nextSlices) > 0 && nextSlices[len(nextSlices)-1].Kind == SliceKindSep {
			nextSlices[len(nextSlices)-1].End = buf.Len()
			return
		}
		nextSlices = append(nextSlices, SourceSlice{
			Kind:  SliceKindSep,
			Start: start,
			End:   buf.Len(),
		})
	}
	appendBlock := func(blk Block, raw []byte) {
		start := buf.Len()
		buf.Write(raw)
		nextSlices = append(nextSlices, SourceSlice{
			Kind:      SliceKindBlock,
			BlockID:   blk.ID,
			Start:     start,
			End:       buf.Len(),
			BlockHash: BlockCanonicalHash(blk),
		})
	}

	emittedSep := make([]bool, len(slices))
	if slices[0].Kind == SliceKindSep && slices[0].End > slices[0].Start {
		appendSep(base[slices[0].Start:slices[0].End])
		emittedSep[0] = true
	}

	trailingIdx := -1
	if len(slices) > 0 && slices[len(slices)-1].Kind == SliceKindSep && !emittedSep[len(slices)-1] {
		trailingIdx = len(slices) - 1
	}

	prevOrigIdx := -1
	for i, blk := range doc.Blocks {
		curOrigIdx, hadOrig := origIdxByID[blk.ID]
		if !hadOrig {
			curOrigIdx = -1
		}

		if i > 0 {
			sep := chooseSeparator(base, slices, emittedSep, prevOrigIdx, curOrigIdx, doc.Blocks[i-1].T, blk.T, eol)
			appendSep(sep)
		}

		var blkBytes []byte
		if hadOrig && BlockCanonicalHash(blk) == slices[curOrigIdx].BlockHash {
			blkBytes = base[slices[curOrigIdx].Start:slices[curOrigIdx].End]
		} else {
			if dest, ok := linkTo(blk, images); ok {
				return nil, nil, fmt.Errorf("block %q holds the image %q inside text, which Markdown export would rewrite as a plain link; nothing was written", blk.ID, dest)
			}
			rendered := exportBlock(blk, 0)
			if eol == "\r\n" {
				rendered = strings.ReplaceAll(rendered, "\n", "\r\n")
			}
			blkBytes = []byte(rendered)
		}
		appendBlock(blk, blkBytes)
		prevOrigIdx = curOrigIdx
	}

	for idx, s := range slices {
		if s.Kind != SliceKindSep || emittedSep[idx] || idx == trailingIdx {
			continue
		}
		if bytes.TrimSpace(base[s.Start:s.End]) != nil && len(bytes.TrimSpace(base[s.Start:s.End])) > 0 {
			if buf.Len() > 0 && !bytes.HasSuffix(buf.Bytes(), []byte("\n")) {
				appendSep([]byte(eol))
			}
			appendSep(base[s.Start:s.End])
			emittedSep[idx] = true
		}
	}

	if trailingIdx >= 0 {
		appendSep(base[slices[trailingIdx].Start:slices[trailingIdx].End])
	} else if buf.Len() > 0 && bytes.HasSuffix(base, []byte("\n")) && !bytes.HasSuffix(buf.Bytes(), []byte("\n")) {
		appendSep([]byte(eol))
	}

	if len(nextSlices) == 0 {
		nextSlices = []SourceSlice{{Kind: SliceKindSep, Start: 0, End: buf.Len()}}
	}
	return buf.Bytes(), nextSlices, nil
}

func imageDestinations(src []byte) map[string]bool {
	dests := map[string]bool{}
	_ = ast.Walk(gfmParser().Parse(text.NewReader(src)), func(n ast.Node, entering bool) (ast.WalkStatus, error) {
		if img, ok := n.(*ast.Image); ok && entering {
			dests[string(img.Destination)] = true
		}
		return ast.WalkContinue, nil
	})
	return dests
}

func linkTo(blk Block, dests map[string]bool) (string, bool) {
	for _, r := range blk.C {
		for _, m := range r.Marks {
			var href string
			if m.Tag == MarkLink && len(m.Args) > 0 && json.Unmarshal(m.Args[0], &href) == nil && dests[href] {
				return href, true
			}
		}
	}
	for _, kid := range blk.Kids {
		if href, ok := linkTo(kid, dests); ok {
			return href, true
		}
	}
	return "", false
}

func chooseSeparator(
	base []byte,
	slices []SourceSlice,
	emittedSep []bool,
	prevOrigIdx, curOrigIdx int,
	prevType, curType string,
	eol string,
) []byte {
	if prevOrigIdx >= 0 && curOrigIdx > prevOrigIdx {
		hasBlockBetween := false
		for k := prevOrigIdx + 1; k < curOrigIdx; k++ {
			if slices[k].Kind == SliceKindBlock {
				hasBlockBetween = true
				break
			}
		}
		if !hasBlockBetween {
			for k := prevOrigIdx + 1; k < curOrigIdx; k++ {
				emittedSep[k] = true
			}
			return base[slices[prevOrigIdx].End:slices[curOrigIdx].Start]
		}
		var preserved bytes.Buffer
		for k := prevOrigIdx + 1; k < curOrigIdx; k++ {
			if slices[k].Kind != SliceKindSep || emittedSep[k] {
				continue
			}
			seg := base[slices[k].Start:slices[k].End]
			if len(bytes.TrimSpace(seg)) > 0 {
				if preserved.Len() == 0 && !bytes.HasPrefix(seg, []byte("\n")) && !bytes.HasPrefix(seg, []byte("\r\n")) {
					preserved.WriteString(eol)
				}
				preserved.Write(seg)
				emittedSep[k] = true
			}
		}
		if preserved.Len() > 0 {
			if !bytes.HasSuffix(preserved.Bytes(), []byte("\n")) {
				preserved.WriteString(eol + eol)
			}
			return preserved.Bytes()
		}
		if curOrigIdx-1 >= 0 && slices[curOrigIdx-1].Kind == SliceKindSep && !emittedSep[curOrigIdx-1] {
			emittedSep[curOrigIdx-1] = true
			return base[slices[curOrigIdx-1].Start:slices[curOrigIdx-1].End]
		}
	}
	if prevType == BlockTodo && curType == BlockTodo {
		return []byte(eol)
	}
	return []byte(eol + eol)
}

func exportDocWithFreshSlices(doc Doc, eol string, trailingNewline bool) ([]byte, []SourceSlice) {
	var (
		buf    bytes.Buffer
		slices []SourceSlice
	)
	if fm := frontmatterOf(doc); fm != "" {
		if eol == "\r\n" && !strings.Contains(fm, "\r\n") {
			fm = strings.ReplaceAll(fm, "\n", "\r\n")
		}
		buf.WriteString(fm)
		slices = append(slices, SourceSlice{Kind: SliceKindSep, Start: 0, End: buf.Len()})
	}
	for i, blk := range doc.Blocks {
		if i > 0 {
			sep := eol + eol
			if doc.Blocks[i-1].T == BlockTodo && blk.T == BlockTodo {
				sep = eol
			}
			start := buf.Len()
			buf.WriteString(sep)
			slices = append(slices, SourceSlice{Kind: SliceKindSep, Start: start, End: buf.Len()})
		}
		rendered := exportBlock(blk, 0)
		if eol == "\r\n" {
			rendered = strings.ReplaceAll(rendered, "\n", "\r\n")
		}
		start := buf.Len()
		buf.WriteString(rendered)
		slices = append(slices, SourceSlice{
			Kind:      SliceKindBlock,
			BlockID:   blk.ID,
			Start:     start,
			End:       buf.Len(),
			BlockHash: BlockCanonicalHash(blk),
		})
	}
	if buf.Len() > 0 && trailingNewline {
		start := buf.Len()
		buf.WriteString(eol)
		slices = append(slices, SourceSlice{Kind: SliceKindSep, Start: start, End: buf.Len()})
	}
	if len(slices) == 0 {
		slices = []SourceSlice{{Kind: SliceKindSep, Start: 0, End: 0}}
	}
	return buf.Bytes(), slices
}

func nodeByteSpan(src []byte, n ast.Node, cursor int) (int, int, bool) {
	switch node := n.(type) {
	case *ast.ThematicBreak:
		return thematicBreakSpan(src, node, cursor)

	case *ast.FencedCodeBlock:
		return fencedCodeSpan(src, node, cursor)

	case *ast.Heading:
		return headingSpan(src, node, cursor)

	case *ast.HTMLBlock:
		return htmlBlockSpan(src, node, cursor)

	case *extast.Table:
		return tableSpan(src, node, cursor)

	case *ast.Blockquote:
		return blockquoteSpan(src, node, cursor)

	case *ast.List, *ast.ListItem:
		return containerSpan(src, node, cursor)

	default:
		minPos, maxPos, ok := collectDescendantOffsets(src, n)
		if !ok {
			if pos := n.Pos(); pos >= cursor && pos < len(src) {
				ls := lineStart(src, pos)
				if ls < cursor {
					ls = cursor
				}
				return ls, lineEndNoEOL(src, ls), true
			}
			return nextNonBlankLineSpan(src, cursor)
		}
		start := lineStart(src, minPos)
		if start < cursor {
			start = cursor
		}
		end := lineEndNoEOL(src, maxPos)
		return start, end, true
	}
}

func thematicBreakSpan(src []byte, tb *ast.ThematicBreak, cursor int) (int, int, bool) {
	if pos := tb.Pos(); pos >= 0 && pos < len(src) {
		ls := lineStart(src, pos)
		if ls < cursor {
			ls = cursor
		}
		return ls, lineEndNoEOL(src, ls), true
	}
	return nextNonBlankLineSpan(src, cursor)
}

func headingSpan(src []byte, h *ast.Heading, cursor int) (int, int, bool) {
	lines := h.Lines()
	if lines.Len() == 0 {
		if pos := h.Pos(); pos >= 0 && pos < len(src) {
			ls := lineStart(src, pos)
			if ls < cursor {
				ls = cursor
			}
			return ls, lineEndNoEOL(src, ls), true
		}
		return nextNonBlankLineSpan(src, cursor)
	}
	firstStart := lineStart(src, lines.At(0).Start)
	if firstStart < cursor {
		firstStart = cursor
	}
	lastSeg := lines.At(lines.Len() - 1)
	end := lineEndNoEOL(src, max(lastSeg.Start, lastSeg.Stop-1))

	firstLine := stripBlockquotePrefix(src[firstStart:lineEndNoEOL(src, firstStart)])
	if !isATXHeadingLine(firstLine) {
		nextStart := nextLineStart(src, end)
		if nextStart < len(src) {
			nextEnd := lineEndNoEOL(src, nextStart)
			underline := bytes.TrimSpace(stripBlockquotePrefix(src[nextStart:nextEnd]))
			if isSetextUnderline(underline) {
				end = nextEnd
			}
		}
	}
	return firstStart, end, true
}

func stripBlockquotePrefix(line []byte) []byte {
	s := line
	for {
		trimmed := bytes.TrimLeft(s, " \t")
		if len(trimmed) > 0 && trimmed[0] == '>' {
			s = trimmed[1:]
			continue
		}
		return trimmed
	}
}

func isATXHeadingLine(trimmed []byte) bool {
	n := 0
	for n < len(trimmed) && n < 6 && trimmed[n] == '#' {
		n++
	}
	if n == 0 {
		return false
	}
	return n == len(trimmed) || trimmed[n] == ' ' || trimmed[n] == '\t'
}

func isSetextUnderline(line []byte) bool {
	if len(line) == 0 {
		return false
	}
	ch := line[0]
	if ch != '=' && ch != '-' {
		return false
	}
	for _, b := range line {
		if b != ch {
			return false
		}
	}
	return true
}

func fencedCodeSpan(src []byte, f *ast.FencedCodeBlock, cursor int) (int, int, bool) {
	var openStart int
	if f.Info != nil {
		openStart = lineStart(src, f.Info.Segment.Start)
	} else if f.Lines().Len() > 0 {
		firstBodyStart := lineStart(src, f.Lines().At(0).Start)
		if firstBodyStart > 0 {
			openStart = prevLineStart(src, firstBodyStart)
		} else {
			openStart = firstBodyStart
		}
	} else if pos := f.Pos(); pos >= 0 && pos < len(src) {
		openStart = lineStart(src, pos)
	} else {
		var ok bool
		openStart, _, ok = nextNonBlankLineSpan(src, cursor)
		if !ok {
			return 0, 0, false
		}
	}
	if openStart < cursor {
		openStart = cursor
	}
	openEnd := lineEndNoEOL(src, openStart)
	fenceCh, fenceLen := parseFenceMarker(src[openStart:openEnd])

	end := openEnd
	if f.Lines().Len() > 0 {
		lastSeg := f.Lines().At(f.Lines().Len() - 1)
		end = lineEndNoEOL(src, max(lastSeg.Start, lastSeg.Stop-1))
	}
	closeStart := nextLineStart(src, end)
	if closeStart < len(src) && fenceLen >= 3 {
		closeEnd := lineEndNoEOL(src, closeStart)
		if isClosingFence(src[closeStart:closeEnd], fenceCh, fenceLen) {
			end = closeEnd
		}
	}
	return openStart, end, true
}

func parseFenceMarker(line []byte) (byte, int) {
	s := bytes.TrimLeft(line, " \t>")
	if len(s) == 0 || (s[0] != '`' && s[0] != '~') {
		return 0, 0
	}
	ch := s[0]
	n := 0
	for n < len(s) && s[n] == ch {
		n++
	}
	return ch, n
}

func isClosingFence(line []byte, ch byte, minLen int) bool {
	s := bytes.TrimLeft(line, " \t>")
	n := 0
	for n < len(s) && s[n] == ch {
		n++
	}
	if n < minLen {
		return false
	}
	return len(bytes.TrimSpace(s[n:])) == 0
}

func htmlBlockSpan(src []byte, h *ast.HTMLBlock, cursor int) (int, int, bool) {
	lines := h.Lines()
	if lines.Len() == 0 {
		return nextNonBlankLineSpan(src, cursor)
	}
	start := lineStart(src, lines.At(0).Start)
	if start < cursor {
		start = cursor
	}
	lastSeg := lines.At(lines.Len() - 1)
	end := lineEndNoEOL(src, max(lastSeg.Start, lastSeg.Stop-1))
	if h.HasClosure() {
		closure := h.ClosureLine
		end = lineEndNoEOL(src, max(closure.Start, closure.Stop-1))
	}
	return start, end, true
}

func tableSpan(src []byte, tbl *extast.Table, cursor int) (int, int, bool) {
	minPos, maxPos, ok := collectDescendantOffsets(src, tbl)
	if !ok {
		return nextNonBlankLineSpan(src, cursor)
	}
	start := lineStart(src, minPos)
	if start < cursor {
		start = cursor
	}
	end := lineEndNoEOL(src, maxPos)
	if tbl.ChildCount() == 1 {
		nextStart := nextLineStart(src, end)
		if nextStart < len(src) {
			nextEnd := lineEndNoEOL(src, nextStart)
			if bytes.Contains(src[nextStart:nextEnd], []byte("-")) {
				end = nextEnd
			}
		}
	}
	return start, end, true
}

func blockquoteSpan(src []byte, bq *ast.Blockquote, cursor int) (int, int, bool) {
	start, end, ok := containerSpan(src, bq, cursor)
	if !ok {
		return nextNonBlankLineSpan(src, cursor)
	}
	for start > cursor {
		prev := prevLineStart(src, start)
		if prev < cursor || prev == start {
			break
		}
		prevLine := bytes.TrimSpace(src[prev:lineEndNoEOL(src, prev)])
		if bytes.Equal(prevLine, []byte(">")) {
			start = prev
			continue
		}
		break
	}
	return start, end, true
}

func containerSpan(src []byte, node ast.Node, cursor int) (int, int, bool) {
	minPos, maxPos, ok := collectDescendantOffsets(src, node)
	if !ok {
		return nextNonBlankLineSpan(src, cursor)
	}
	start := lineStart(src, minPos)
	if start < cursor {
		start = cursor
	}
	end := lineEndNoEOL(src, maxPos)

	_ = ast.Walk(node, func(desc ast.Node, entering bool) (ast.WalkStatus, error) {
		if !entering {
			return ast.WalkContinue, nil
		}
		switch d := desc.(type) {
		case *ast.FencedCodeBlock:
			if fs, fe, fok := fencedCodeSpan(src, d, start); fok {
				if fs < start && fs >= cursor {
					start = fs
				}
				if fe > end {
					end = fe
				}
			}
		case *ast.HTMLBlock:
			if hs, he, hok := htmlBlockSpan(src, d, start); hok {
				if hs < start && hs >= cursor {
					start = hs
				}
				if he > end {
					end = he
				}
			}
		case *ast.Heading:
			if hs, he, hok := headingSpan(src, d, start); hok {
				if hs < start && hs >= cursor {
					start = hs
				}
				if he > end {
					end = he
				}
			}
		case *extast.Table:
			if ts, te, tok := tableSpan(src, d, start); tok {
				if ts < start && ts >= cursor {
					start = ts
				}
				if te > end {
					end = te
				}
			}
		case *ast.ThematicBreak:
			if bs, be, bok := thematicBreakSpan(src, d, start); bok {
				if bs < start && bs >= cursor {
					start = bs
				}
				if be > end {
					end = be
				}
			}
		}
		return ast.WalkContinue, nil
	})
	return start, end, true
}

func collectDescendantOffsets(src []byte, root ast.Node) (minPos, maxPos int, ok bool) {
	minPos = len(src)
	maxPos = -1
	addSeg := func(seg text.Segment) {
		if seg.Start < 0 || seg.Stop < seg.Start || seg.Stop > len(src) {
			return
		}
		if seg.Start < minPos {
			minPos = seg.Start
		}
		endPos := seg.Start
		if seg.Stop > seg.Start {
			endPos = seg.Stop - 1
		}
		if endPos > maxPos {
			maxPos = endPos
		}
		ok = true
	}

	_ = ast.Walk(root, func(n ast.Node, entering bool) (ast.WalkStatus, error) {
		if !entering {
			return ast.WalkContinue, nil
		}
		if n.Type() == ast.TypeBlock {
			if pos := n.Pos(); pos >= 0 && pos < len(src) {
				addSeg(text.Segment{Start: pos, Stop: pos + 1})
			}
			lines := n.Lines()
			for i := range lines.Len() {
				addSeg(lines.At(i))
			}
			if f, isFence := n.(*ast.FencedCodeBlock); isFence && f.Info != nil {
				addSeg(f.Info.Segment)
			}
			if h, isHTML := n.(*ast.HTMLBlock); isHTML && h.HasClosure() {
				addSeg(h.ClosureLine)
			}
		}
		switch inline := n.(type) {
		case *ast.Text:
			addSeg(inline.Segment)
		case *ast.RawHTML:
			for i := range inline.Segments.Len() {
				addSeg(inline.Segments.At(i))
			}
		}
		return ast.WalkContinue, nil
	})
	return minPos, maxPos, ok
}

func lineStart(src []byte, pos int) int {
	if pos <= 0 {
		return 0
	}
	if pos > len(src) {
		pos = len(src)
	}
	for pos > 0 && src[pos-1] != '\n' {
		pos--
	}
	return pos
}

func lineEndNoEOL(src []byte, pos int) int {
	if pos < 0 {
		pos = 0
	}
	if pos >= len(src) {
		return len(src)
	}
	if src[pos] == '\n' {
		if pos > 0 && src[pos-1] == '\r' {
			return pos - 1
		}
		return pos
	}
	for pos < len(src) && src[pos] != '\n' {
		pos++
	}
	if pos > 0 && src[pos-1] == '\r' {
		return pos - 1
	}
	return pos
}

func nextLineStart(src []byte, lineEnd int) int {
	pos := lineEnd
	if pos < len(src) && src[pos] == '\r' {
		pos++
	}
	if pos < len(src) && src[pos] == '\n' {
		pos++
	}
	return pos
}

func prevLineStart(src []byte, curLineStart int) int {
	if curLineStart <= 0 {
		return 0
	}
	pos := curLineStart - 1
	if pos > 0 && src[pos] == '\n' {
		pos--
	}
	if pos > 0 && src[pos] == '\r' {
		pos--
	}
	return lineStart(src, pos)
}

func nextNonBlankLineSpan(src []byte, cursor int) (int, int, bool) {
	pos := cursor
	for pos < len(src) {
		ls := pos
		le := lineEndNoEOL(src, ls)
		if len(bytes.TrimSpace(src[ls:le])) > 0 {
			return ls, le, true
		}
		next := nextLineStart(src, le)
		if next <= pos {
			break
		}
		pos = next
	}
	return 0, 0, false
}
