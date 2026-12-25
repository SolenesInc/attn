package attndoc

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"slices"
	"strconv"
	"strings"
)

var (
	ErrPassageNotFound        = errors.New("attndoc: passage not found")
	ErrPassageNotUnique       = errors.New("attndoc: passage appears more than once")
	ErrRichBlockDeleteRefused = errors.New("attndoc: refusing to delete rich block without allow_delete")
	ErrSectionNotFound        = errors.New("attndoc: section not found")
)

type ProjectOpts struct {
	Blocks  bool
	Section string
}

type Projection struct {
	Markdown string
	BlockIDs []string
}

type Guard struct {
	AllowDelete bool
}

type PatchOp struct {
	Op       string          `json:"op"`
	ID       string          `json:"id,omitempty"`
	After    string          `json:"after,omitempty"`
	Parent   string          `json:"parent,omitempty"`
	Index    int             `json:"index,omitempty"`
	Markdown string          `json:"markdown,omitempty"`
	Block    *Block          `json:"block,omitempty"`
	Key      string          `json:"key,omitempty"`
	Value    json.RawMessage `json:"value,omitempty"`
	At       int             `json:"at,omitempty"`
	Del      int             `json:"del,omitempty"`
	Ins      string          `json:"ins,omitempty"`
	Start    int             `json:"start,omitempty"`
	End      int             `json:"end,omitempty"`
	Mark     *Mark           `json:"mark,omitempty"`
	Mode     string          `json:"mode,omitempty"`
	NewID    string          `json:"new_id,omitempty"`
	NewType  string          `json:"new_type,omitempty"`
	TargetID string          `json:"target_id,omitempty"`
	SourceID string          `json:"source_id,omitempty"`
}

func ProjectMarkdown(doc Doc, opts ProjectOpts) (Projection, error) {
	blocks := doc.Blocks
	if section := strings.TrimSpace(opts.Section); section != "" {
		sliced, ok := sliceSection(doc.Blocks, section)
		if !ok {
			return Projection{}, fmt.Errorf("%w: %q", ErrSectionNotFound, section)
		}
		blocks = sliced
	}
	sub := Doc{V: SchemaVersion, Blocks: blocks}
	ids := collectOrderedBlockIDs(blocks)
	if !opts.Blocks {
		return Projection{
			Markdown: ExportMarkdown(sub),
			BlockIDs: ids,
		}, nil
	}
	var parts []string
	for _, blk := range blocks {
		if rendered := projectAnnotatedBlock(blk, 0); rendered != "" {
			parts = append(parts, rendered)
		}
	}
	md := ""
	if len(parts) > 0 {
		md = strings.Join(parts, "\n\n") + "\n"
	}
	return Projection{
		Markdown: md,
		BlockIDs: ids,
	}, nil
}

func projectAnnotatedBlock(blk Block, indent int) string {
	pad := strings.Repeat("  ", indent)
	if IsRichBlock(blk.T) {
		openTag := formatBlockTag(blk, len(blk.Kids) == 0 && len(blk.C) == 0)
		if len(blk.Kids) == 0 && len(blk.C) == 0 {
			return pad + openTag
		}
		var inner []string
		if text := exportProseRuns(blk.C, ""); text != "" {
			inner = append(inner, pad+"  "+text)
		}
		for _, kid := range blk.Kids {
			if rendered := projectAnnotatedBlock(kid, indent+1); rendered != "" {
				inner = append(inner, rendered)
			}
		}
		return pad + openTag + "\n" + strings.Join(inner, "\n") + "\n" + pad + "</attn-block>"
	}
	if len(blk.Kids) > 0 && (blk.T == BlockBullet || blk.T == BlockOrdered || blk.T == BlockQuote) {
		var lines []string
		lines = append(lines, fmt.Sprintf("%s[%s] (%s)", pad, blk.ID, blk.T))
		for _, kid := range blk.Kids {
			if rendered := projectAnnotatedBlock(kid, indent+1); rendered != "" {
				lines = append(lines, rendered)
			}
		}
		return strings.Join(lines, "\n")
	}
	rendered := exportBlock(blk, 0)
	if rendered == "" {
		return fmt.Sprintf("%s[%s] (%s)", pad, blk.ID, blk.T)
	}
	lines := strings.Split(rendered, "\n")
	lines[0] = fmt.Sprintf("%s[%s] %s", pad, blk.ID, lines[0])
	for i := 1; i < len(lines); i++ {
		lines[i] = pad + "  " + lines[i]
	}
	return strings.Join(lines, "\n")
}

func formatBlockTag(blk Block, selfClosing bool) string {
	var b strings.Builder
	fmt.Fprintf(&b, `<attn-block id=%q type=%q`, blk.ID, blk.T)
	for _, k := range slices.Sorted(maps.Keys(blk.Attrs)) {
		fmt.Fprintf(&b, ` %s=%q`, k, string(blk.Attrs[k]))
	}
	if selfClosing {
		b.WriteString("/>")
	} else {
		b.WriteByte('>')
	}
	return b.String()
}

func sliceSection(blocks []Block, target string) ([]Block, bool) {
	for i, blk := range blocks {
		if blk.ID == target {
			if lvl := headingLevel(blk); lvl > 0 {
				return sliceHeadingRange(blocks, i, lvl), true
			}
			return []Block{blk}, true
		}
	}
	if blk := findBlockPtr(blocks, target); blk != nil {
		return []Block{*blk}, true
	}
	want := strings.ToLower(strings.TrimSpace(target))
	for i, blk := range blocks {
		if lvl := headingLevel(blk); lvl > 0 {
			title := strings.ToLower(strings.TrimSpace(RunsPlainText(blk.C)))
			if title == want {
				return sliceHeadingRange(blocks, i, lvl), true
			}
		}
	}
	for i, blk := range blocks {
		if lvl := headingLevel(blk); lvl > 0 {
			title := strings.ToLower(strings.TrimSpace(RunsPlainText(blk.C)))
			if strings.Contains(title, want) {
				return sliceHeadingRange(blocks, i, lvl), true
			}
		}
	}
	return nil, false
}

func sliceHeadingRange(blocks []Block, start, level int) []Block {
	end := len(blocks)
	for j := start + 1; j < len(blocks); j++ {
		if lvl := headingLevel(blocks[j]); lvl > 0 && lvl <= level {
			end = j
			break
		}
	}
	return blocks[start:end]
}

func headingLevel(blk Block) int {
	switch blk.T {
	case BlockHeading1:
		return 1
	case BlockHeading2:
		return 2
	case BlockHeading3:
		if n, ok := blk.AttrInt("level"); ok && n >= 4 && n <= 6 {
			return n
		}
		return 3
	default:
		return 0
	}
}

func collectOrderedBlockIDs(blocks []Block) []string {
	var ids []string
	var walk func([]Block)
	walk = func(list []Block) {
		for _, b := range list {
			if b.ID != "" {
				ids = append(ids, b.ID)
			}
			if len(b.Kids) > 0 {
				walk(b.Kids)
			}
		}
	}
	walk(blocks)
	return ids
}

type inlineMatch struct {
	blk Block
	idx int
	md  string
}

func PlanStrReplace(doc Doc, oldStr, newStr string, guard Guard) ([]Op, error) {
	if oldStr == "" {
		return nil, fmt.Errorf("%w: old text is empty", ErrInvalidOp)
	}

	var plainMatches []inlineMatch
	var mdMatches []inlineMatch

	var walk func([]Block)
	walk = func(list []Block) {
		for _, b := range list {
			if len(b.C) > 0 {
				plain := RunsPlainText(b.C)
				if c := strings.Count(plain, oldStr); c > 0 {
					idx := strings.Index(plain, oldStr)
					for range c {
						plainMatches = append(plainMatches, inlineMatch{blk: b, idx: idx})
					}
				}
				md := exportInlineForBlock(b)
				if c := strings.Count(md, oldStr); c > 0 {
					idx := strings.Index(md, oldStr)
					for range c {
						mdMatches = append(mdMatches, inlineMatch{blk: b, idx: idx, md: md})
					}
				}
			}
			if len(b.Kids) > 0 {
				walk(b.Kids)
			}
		}
	}
	walk(doc.Blocks)

	startsBlock := func(m inlineMatch, text string) bool {
		if isVerbatimBlock(m.blk.T) || m.blk.T == BlockTableCell || !strings.Contains(newStr, "\n") {
			return false
		}
		before, after := text[:m.idx], text[m.idx+len(oldStr):]
		return !isOneParagraph(strings.ReplaceAll(before, "\n", " ") + newStr + strings.ReplaceAll(after, "\n", " "))
	}

	if len(plainMatches) == 1 && startsBlock(plainMatches[0], RunsPlainText(plainMatches[0].blk.C)) {
		return planBlocksInPassage(doc, plainMatches[0], oldStr, newStr, guard)
	}

	if len(plainMatches) == 1 && (isVerbatimBlock(plainMatches[0].blk.T) || !containsInlineMarkdown(newStr)) {
		m := plainMatches[0]
		if !guard.AllowDelete && IsRichBlock(m.blk.T) && newStr == "" && m.idx == 0 && len(oldStr) == len(RunsPlainText(m.blk.C)) {
			return nil, fmt.Errorf("%w: block %s (%s)", ErrRichBlockDeleteRefused, m.blk.ID, m.blk.T)
		}
		return spliceKeepingReplacedMarks(m.blk.ID, m.idx, len(oldStr), newStr), nil
	}

	if len(mdMatches) == 1 && !startsBlock(mdMatches[0], mdMatches[0].md) {
		m := mdMatches[0]
		if m.blk.T == BlockTableCell {
			newStr = strings.ReplaceAll(newStr, "\n", "<br>")
		}
		updatedMD := m.md[:m.idx] + newStr + m.md[m.idx+len(oldStr):]
		if !guard.AllowDelete && IsRichBlock(m.blk.T) && strings.TrimSpace(updatedMD) == "" {
			return nil, fmt.Errorf("%w: block %s (%s)", ErrRichBlockDeleteRefused, m.blk.ID, m.blk.T)
		}
		updated := CloneBlock(m.blk)
		if isVerbatimBlock(m.blk.T) {
			updated.C = nonEmptyPlainRun(updatedMD)
		} else {
			updated.C = replaceRunsMarkdownSpan(m.blk, m.idx, m.idx+len(oldStr), newStr)
		}
		return []Op{{
			Op:      OpReplace,
			BlockID: m.blk.ID,
			Block:   &updated,
		}}, nil
	}

	if len(plainMatches) > 1 || len(mdMatches) > 1 {
		return nil, ErrPassageNotUnique
	}

	return planTopLevelSpanReplace(doc, oldStr, newStr, guard)
}

func spliceKeepingReplacedMarks(blockID string, at, del int, ins string) []Op {
	if ins == "" {
		return []Op{{Op: OpSplice, BlockID: blockID, At: at, Del: del}}
	}
	return []Op{
		{Op: OpSplice, BlockID: blockID, At: at + del, Ins: ins},
		{Op: OpSplice, BlockID: blockID, At: at, Del: del},
	}
}

const passageMark = "\x00"

func planBlocksInPassage(doc Doc, m inlineMatch, oldStr, newStr string, guard Guard) ([]Op, error) {
	same := 0
	for same < min(len(oldStr), len(newStr)) && oldStr[same] == newStr[same] {
		same++
	}
	for !isUTF8Start(oldStr, same) || !isUTF8Start(newStr, same) {
		same--
	}
	marked := CloneDoc(doc)
	blk := findBlockPtr(marked.Blocks, m.blk.ID)
	blk.C = markPassage(blk.C, m.idx+same, m.idx+len(oldStr))
	before, after, found := strings.Cut(joinSegments(exportTopLevelSegments(marked.Blocks)), passageMark)
	if !found {
		return nil, ErrPassageNotFound
	}
	segs := exportTopLevelSegments(doc.Blocks)
	return planBodyDiff(doc, segs, joinSegments(segs), before+newStr[same:]+after, guard)
}

func markPassage(runs []Run, start, end int) []Run {
	var before, after []Run
	pos := 0
	for _, r := range runs {
		if pos < start {
			before = append(before, Run{Text: r.Text[:min(len(r.Text), start-pos)], Marks: r.Marks})
		}
		if pos+len(r.Text) > end {
			after = append(after, Run{Text: r.Text[max(0, end-pos):], Marks: r.Marks})
		}
		pos += len(r.Text)
	}
	return slices.Concat(before, []Run{{Text: passageMark}}, after)
}

func planTopLevelSpanReplace(doc Doc, oldStr, newStr string, guard Guard) ([]Op, error) {
	segs := exportTopLevelSegments(doc.Blocks)
	body := joinSegments(segs)
	switch strings.Count(body, oldStr) {
	case 0:
		return nil, ErrPassageNotFound
	case 1:
		return planBodyDiff(doc, segs, body, strings.Replace(body, oldStr, newStr, 1), guard)
	default:
		return nil, ErrPassageNotUnique
	}
}

func bodyOfWholeDocText(text, frontmatter, oldBody string) (string, error) {
	lead, rest, ok := splitLeadingFrontmatter(text)
	if frontmatter == "" || !ok {
		return text, nil
	}
	lead = strings.TrimSpace(lead)
	if lead == strings.TrimSpace(strings.ReplaceAll(frontmatter, "\r\n", "\n")) {
		return rest, nil
	}
	if strings.HasPrefix(oldBody, lead) {
		return text, nil
	}
	return "", fmt.Errorf("%w: the --- section at the top differs from the document's front matter, which this edit cannot change; send the front matter as exported", ErrInvalidOp)
}

func PlanWholeDocDiff(doc Doc, newMarkdown string, guard Guard) ([]Op, error) {
	segs := exportTopLevelSegments(doc.Blocks)
	oldBody := joinSegments(segs)
	newBody, err := bodyOfWholeDocText(strings.ReplaceAll(newMarkdown, "\r\n", "\n"), frontmatterOf(doc), oldBody)
	if err != nil {
		return nil, err
	}
	return planBodyDiff(doc, segs, oldBody, newBody, guard)
}

func planBodyDiff(doc Doc, segs []topLevelSegment, oldBody, newBody string, guard Guard) ([]Op, error) {
	newText := strings.TrimRight(newBody, "\n")
	if oldBody == newText {
		return nil, nil
	}

	prefix := 0
	rem := newText
	for prefix < len(segs) {
		r := segs[prefix].text
		if rem == r {
			rem = ""
			prefix++
			break
		}
		if strings.HasPrefix(rem, r+"\n\n") {
			rem = rem[len(r)+2:]
			prefix++
			continue
		}
		break
	}

	suffix := len(segs)
	for suffix > prefix {
		r := segs[suffix-1].text
		if rem == r {
			rem = ""
			suffix--
			break
		}
		if strings.HasSuffix(rem, "\n\n"+r) {
			rem = rem[:len(rem)-len(r)-2]
			suffix--
			continue
		}
		break
	}

	type diffRegion struct {
		firstBlock int
		lastBlock  int
		newMD      string
	}
	var regions []diffRegion
	var splitRegions func(segStart, segEnd int, text string)
	splitRegions = func(segStart, segEnd int, text string) {
		if segStart >= segEnd {
			if strings.TrimSpace(text) != "" {
				insertAt := len(doc.Blocks)
				if segStart < len(segs) {
					insertAt = segs[segStart].first
				}
				regions = append(regions, diffRegion{firstBlock: insertAt, lastBlock: insertAt - 1, newMD: text})
			}
			return
		}
		for i := segStart; i < segEnd; i++ {
			blk := doc.Blocks[segs[i].first]
			if !blockContainsRich(blk) || segs[i].text == "" {
				continue
			}
			r := segs[i].text
			if strings.Count(text, r) != 1 {
				continue
			}
			pos := strings.Index(text, r)
			end := pos + len(r)
			leftOK := pos == 0 || (pos >= 2 && text[pos-2:pos] == "\n\n")
			rightOK := end == len(text) || (end+2 <= len(text) && text[end:end+2] == "\n\n")
			if !leftOK || !rightOK {
				continue
			}
			leftText := ""
			if pos >= 2 {
				leftText = text[:pos-2]
			}
			rightText := ""
			if end+2 <= len(text) {
				rightText = text[end+2:]
			}
			splitRegions(segStart, i, leftText)
			splitRegions(i+1, segEnd, rightText)
			return
		}
		regions = append(regions, diffRegion{
			firstBlock: segs[segStart].first,
			lastBlock:  segs[segEnd-1].last,
			newMD:      text,
		})
	}
	splitRegions(prefix, suffix, rem)

	existingIDs := collectBlockIDs(doc.Blocks)
	var ops []Op
	for rIdx := len(regions) - 1; rIdx >= 0; rIdx-- {
		reg := regions[rIdx]
		var oldSlice []Block
		if reg.lastBlock >= reg.firstBlock {
			oldSlice = doc.Blocks[reg.firstBlock : reg.lastBlock+1]
		}
		var newBlocks []Block
		if strings.TrimSpace(reg.newMD) != "" {
			newBlocks = importBlocks(reg.newMD)
		}
		if !guard.AllowDelete {
			if richType, dropped := droppedRichType(oldSlice, newBlocks); dropped {
				return nil, fmt.Errorf("%w: %s", ErrRichBlockDeleteRefused, richType)
			}
		}
		for i := range newBlocks {
			if i < len(oldSlice) && newBlocks[i].T == oldSlice[i].T {
				keepUnchangedParts(oldSlice[i], readBack(oldSlice[i]), &newBlocks[i], existingIDs, fmt.Sprintf("diff_%d_%d", rIdx, i))
			} else {
				ensureFreshBlockIDs(&newBlocks[i], existingIDs, fmt.Sprintf("diff_%d_%d", rIdx, i))
			}
		}
		oldCount := len(oldSlice)
		common := min(oldCount, len(newBlocks))
		for i := range common {
			targetID := oldSlice[i].ID
			blk := CloneBlock(newBlocks[i])
			blk.ID = targetID
			ops = append(ops, Op{Op: OpReplace, BlockID: targetID, Block: &blk})
		}
		for i := oldCount - 1; i >= common; i-- {
			ops = append(ops, Op{Op: OpDelete, BlockID: oldSlice[i].ID})
		}
		for i := common; i < len(newBlocks); i++ {
			blk := CloneBlock(newBlocks[i])
			ops = append(ops, Op{Op: OpInsert, ParentID: "", Index: reg.firstBlock + i, Block: &blk})
		}
	}
	return ops, nil
}

func keepUnchangedParts(was, wasRead Block, now *Block, used map[string]bool, seed string) {
	if sameMarkdown(wasRead, *now) {
		*now = CloneBlock(was)
		return
	}
	now.ID = was.ID
	wasText := exportProseRuns(was.C, "")
	if wasText == exportProseRuns(wasRead.C, "") && wasText == exportProseRuns(now.C, "") {
		now.C = CloneBlock(was).C
	}
	wasEnd, nowEnd := len(was.Kids), len(now.Kids)
	sameType := func(a, b Block) bool { return a.T == b.T }
	if was.T == BlockTable || !slices.EqualFunc(was.Kids, wasRead.Kids, sameType) {
		wasEnd = 0
	}
	for min(wasEnd, nowEnd) > 0 && sameMarkdown(wasRead.Kids[wasEnd-1], now.Kids[nowEnd-1]) {
		wasEnd--
		nowEnd--
		now.Kids[nowEnd] = CloneBlock(was.Kids[wasEnd])
	}
	for i := range nowEnd {
		kidSeed := seed + "_" + strconv.Itoa(i)
		if i < wasEnd && was.Kids[i].T == now.Kids[i].T {
			keepUnchangedParts(was.Kids[i], wasRead.Kids[i], &now.Kids[i], used, kidSeed)
		} else {
			ensureFreshBlockIDs(&now.Kids[i], used, kidSeed)
		}
	}
}

func readBack(blk Block) Block {
	if read := importBlocks(exportBlock(blk, 0)); len(read) == 1 && read[0].T == blk.T {
		return read[0]
	}
	return Block{T: blk.T}
}

func sameMarkdown(a, b Block) bool {
	return a.T == b.T && exportBlock(a, 0) == exportBlock(b, 0)
}

func PlanPatch(doc Doc, patches []PatchOp, guard Guard) ([]Op, error) {
	if len(patches) == 0 {
		return nil, fmt.Errorf("%w: patch requires at least one op", ErrInvalidOp)
	}
	cur := CloneDoc(doc)
	usedIDs := collectBlockIDs(cur.Blocks)
	var planned []Op

	for i, p := range patches {
		switch p.Op {
		case "replace":
			if p.ID == "" {
				return nil, fmt.Errorf("%w: patch[%d] replace requires id", ErrInvalidOp, i)
			}
			existing := findBlockPtr(cur.Blocks, p.ID)
			if existing == nil {
				return nil, fmt.Errorf("%w: patch[%d] block %q not found", ErrInvalidOp, i, p.ID)
			}
			var repl Block
			if p.Block != nil {
				repl = CloneBlock(*p.Block)
				repl.ID = p.ID
			} else {
				imported := importBlocks(p.Markdown)
				if len(imported) != 1 {
					return nil, fmt.Errorf("%w: patch[%d] replace markdown must produce 1 block, got %d", ErrInvalidOp, i, len(imported))
				}
				repl = imported[0]
				repl.ID = p.ID
			}
			if _, dropped := droppedRichType([]Block{*existing}, []Block{repl}); dropped && !guard.AllowDelete {
				return nil, fmt.Errorf("%w: block %s (%s)", ErrRichBlockDeleteRefused, existing.ID, existing.T)
			}
			for id := range collectBlockIDs([]Block{*existing}) {
				delete(usedIDs, id)
			}
			usedIDs[p.ID] = true
			for k := range repl.Kids {
				ensureFreshBlockIDs(&repl.Kids[k], usedIDs, fmt.Sprintf("patch_%d_%d", i, k))
			}
			op := Op{Op: OpReplace, BlockID: p.ID, Block: &repl}
			next, rec, err := applyOpInPlace(&cur, op)
			if err != nil {
				return nil, fmt.Errorf("patch[%d]: %w", i, err)
			}
			cur = next
			planned = append(planned, rec)

		case "insert_after", "insert":
			parentID := p.Parent
			insertIdx := p.Index
			if p.Op == "insert_after" && p.After != "" {
				pid, _, _, idx, ok := findBlockSlot(&cur.Blocks, "", "", p.After)
				if !ok {
					return nil, fmt.Errorf("%w: patch[%d] after block %q not found", ErrInvalidOp, i, p.After)
				}
				parentID = pid
				insertIdx = idx + 1
			}
			var toInsert []Block
			if p.Block != nil {
				toInsert = []Block{CloneBlock(*p.Block)}
			} else if p.Markdown != "" {
				toInsert = importBlocks(p.Markdown)
			}
			if len(toInsert) == 0 {
				return nil, fmt.Errorf("%w: patch[%d] %s requires block or markdown", ErrInvalidOp, i, p.Op)
			}
			for j := range toInsert {
				if toInsert[j].ID == "" || usedIDs[toInsert[j].ID] {
					ensureFreshBlockIDs(&toInsert[j], usedIDs, fmt.Sprintf("patch_%d_%d", i, j))
				} else {
					for id := range collectBlockIDs([]Block{toInsert[j]}) {
						usedIDs[id] = true
					}
				}
				blk := CloneBlock(toInsert[j])
				op := Op{Op: OpInsert, ParentID: parentID, Index: insertIdx + j, Block: &blk}
				next, rec, err := applyOpInPlace(&cur, op)
				if err != nil {
					return nil, fmt.Errorf("patch[%d]: %w", i, err)
				}
				cur = next
				planned = append(planned, rec)
			}

		case "delete":
			if p.ID == "" {
				return nil, fmt.Errorf("%w: patch[%d] delete requires id", ErrInvalidOp, i)
			}
			existing := findBlockPtr(cur.Blocks, p.ID)
			if existing == nil {
				return nil, fmt.Errorf("%w: patch[%d] block %q not found", ErrInvalidOp, i, p.ID)
			}
			if !guard.AllowDelete && blockContainsRich(*existing) {
				return nil, fmt.Errorf("%w: block %s (%s)", ErrRichBlockDeleteRefused, existing.ID, existing.T)
			}
			op := Op{Op: OpDelete, BlockID: p.ID}
			next, rec, err := applyOpInPlace(&cur, op)
			if err != nil {
				return nil, fmt.Errorf("patch[%d]: %w", i, err)
			}
			cur = next
			planned = append(planned, rec)

		case "move":
			op := Op{Op: OpMove, BlockID: p.ID, ParentID: p.Parent, Index: p.Index}
			next, rec, err := applyOpInPlace(&cur, op)
			if err != nil {
				return nil, fmt.Errorf("patch[%d]: %w", i, err)
			}
			cur = next
			planned = append(planned, rec)

		case "set_attr":
			op := Op{Op: OpSetAttr, BlockID: p.ID, Key: p.Key, Value: p.Value}
			next, rec, err := applyOpInPlace(&cur, op)
			if err != nil {
				return nil, fmt.Errorf("patch[%d]: %w", i, err)
			}
			cur = next
			planned = append(planned, rec)

		case "splice":
			op := Op{Op: OpSplice, BlockID: p.ID, At: p.At, Del: p.Del, Ins: p.Ins}
			next, rec, err := applyOpInPlace(&cur, op)
			if err != nil {
				return nil, fmt.Errorf("patch[%d]: %w", i, err)
			}
			cur = next
			planned = append(planned, rec)

		case "format":
			mode := p.Mode
			if mode == "" {
				mode = FormatAdd
			}
			op := Op{Op: OpFormat, BlockID: p.ID, Start: p.Start, End: p.End, Mark: p.Mark, Mode: mode}
			next, rec, err := applyOpInPlace(&cur, op)
			if err != nil {
				return nil, fmt.Errorf("patch[%d]: %w", i, err)
			}
			cur = next
			planned = append(planned, rec)

		case "split":
			newID := p.NewID
			if newID == "" {
				newID = allocateFreshID(usedIDs, fmt.Sprintf("split_%d", i))
			}
			usedIDs[newID] = true
			op := Op{Op: OpSplit, BlockID: p.ID, At: p.At, NewID: newID, NewType: p.NewType}
			next, rec, err := applyOpInPlace(&cur, op)
			if err != nil {
				return nil, fmt.Errorf("patch[%d]: %w", i, err)
			}
			cur = next
			planned = append(planned, rec)

		case "join":
			source := findBlockPtr(cur.Blocks, p.SourceID)
			if source != nil && !guard.AllowDelete && blockContainsRich(*source) {
				return nil, fmt.Errorf("%w: block %s (%s)", ErrRichBlockDeleteRefused, source.ID, source.T)
			}
			op := Op{Op: OpJoin, TargetID: p.TargetID, SourceID: p.SourceID}
			next, rec, err := applyOpInPlace(&cur, op)
			if err != nil {
				return nil, fmt.Errorf("patch[%d]: %w", i, err)
			}
			cur = next
			planned = append(planned, rec)

		default:
			return nil, fmt.Errorf("%w: patch[%d] unknown op %q", ErrInvalidOp, i, p.Op)
		}
	}
	return planned, nil
}

func BlockCanonicalValues(doc Doc) (map[string]string, error) {
	out := map[string]string{}
	var walk func([]Block) error
	walk = func(list []Block) error {
		for _, blk := range list {
			raw, err := blk.MarshalJSON()
			if err != nil {
				return err
			}
			out[blk.ID] = string(raw)
			if len(blk.Kids) > 0 {
				if err := walk(blk.Kids); err != nil {
					return err
				}
			}
		}
		return nil
	}
	if err := walk(doc.Blocks); err != nil {
		return nil, err
	}
	return out, nil
}

func exportInlineForBlock(blk Block) string {
	switch blk.T {
	case BlockCode, BlockMermaid, BlockRawMD:
		return RunsPlainText(blk.C)
	case BlockTableCell:
		return formatTableCell(blk.C)
	case BlockHeading1, BlockHeading2, BlockHeading3, BlockToggle:
		return exportSingleLineRuns(blk.C)
	default:
		return exportProseRuns(blk.C, "")
	}
}

func isVerbatimBlock(blockType string) bool {
	return blockType == BlockCode || blockType == BlockMermaid || blockType == BlockRawMD
}

func containsInlineMarkdown(s string) bool {
	return strings.ContainsAny(s, "*_`~[]<>\\")
}

func replaceRunsMarkdownSpan(blk Block, mStart, mEnd int, newStr string) []Run {
	lineBreak := "\\\n"
	escapePipe := false
	switch blk.T {
	case BlockTableCell:
		lineBreak = "<br>"
		escapePipe = true
	case BlockHeading1, BlockHeading2, BlockHeading3, BlockToggle:
		lineBreak = "<br>"
	}
	spans := exportRunGroupSpans(blk.C, lineBreak, escapePipe)
	firstGroup, lastGroup := -1, -1
	for i, sp := range spans {
		if sp.end <= mStart || sp.start >= mEnd {
			continue
		}
		if firstGroup < 0 {
			firstGroup = i
		}
		lastGroup = i
	}
	if firstGroup < 0 {
		return blk.C
	}
	firstRun := spans[firstGroup].firstRun
	lastRun := spans[lastGroup].lastRun
	var segBuf strings.Builder
	for i := firstGroup; i <= lastGroup; i++ {
		segBuf.WriteString(spans[i].md)
	}
	sliceMD := segBuf.String()
	localStart := mStart - spans[firstGroup].start
	localEnd := mEnd - spans[firstGroup].start
	keepBreaks := strings.NewReplacer("\\\n", "<br>")
	replacedSlice := keepBreaks.Replace(sliceMD[:localStart]) + newStr + keepBreaks.Replace(sliceMD[localEnd:])
	parsedMid := parseStrictInlineRuns(replacedSlice)
	out := make([]Run, 0, len(blk.C)-(lastRun-firstRun)+len(parsedMid))
	for _, r := range blk.C[:firstRun] {
		out = append(out, Run{Text: r.Text, Marks: cloneMarksDeep(r.Marks)})
	}
	out = append(out, parsedMid...)
	for _, r := range blk.C[lastRun+1:] {
		out = append(out, Run{Text: r.Text, Marks: cloneMarksDeep(r.Marks)})
	}
	return coalesceRuns(out)
}

const inlineSentinel = "ATTNDOCINLINE"

func isOneParagraph(text string) bool {
	if strings.Contains(text, "\n\n") {
		return false
	}
	text = unindented(text)
	alone := importBlocks(inlineSentinel + text)
	inNumberedList := importBlocks("1. " + inlineSentinel + text)
	return len(alone) == 1 && alone[0].T == BlockParagraph &&
		len(inNumberedList) == 1 && len(inNumberedList[0].Kids) == 1 && len(inNumberedList[0].Kids[0].Kids) == 0
}

func unindented(text string) string {
	lines := strings.Split(text, "\n")
	for i := range lines {
		lines[i] = strings.TrimLeft(lines[i], " \t")
	}
	return strings.Join(lines, "\n")
}

func parseStrictInlineRuns(md string) []Run {
	if md == "" {
		return nil
	}
	imported := ImportMarkdown(inlineSentinel + md)
	if len(imported.Blocks) == 0 {
		return nonEmptyPlainRun(md)
	}
	var runs []Run
	for i, blk := range imported.Blocks {
		if i > 0 {
			runs = append(runs, Run{Text: "\n"})
		}
		runs = append(runs, blk.C...)
	}
	runs = trimLeadingRunBytes(runs, len(inlineSentinel))
	return coalesceRuns(append(runs, Run{Text: md[len(strings.TrimRight(md, " ")):]}))
}

func trimLeadingRunBytes(runs []Run, drop int) []Run {
	rem := drop
	var out []Run
	for _, r := range runs {
		if rem >= len(r.Text) {
			rem -= len(r.Text)
			continue
		}
		out = append(out, Run{Text: r.Text[rem:], Marks: r.Marks})
		rem = 0
	}
	return out
}

func blockContainsRich(blk Block) bool {
	if IsRichBlock(blk.T) {
		return true
	}
	for _, kid := range blk.Kids {
		if blockContainsRich(kid) {
			return true
		}
	}
	return false
}

func droppedRichType(before, after []Block) (string, bool) {
	beforeRich := countRichBlocks(before)
	afterRich := countRichBlocks(after)
	for _, richType := range slices.Sorted(maps.Keys(beforeRich)) {
		if afterRich[richType] < beforeRich[richType] {
			return richType, true
		}
	}
	return "", false
}

func countRichBlocks(blocks []Block) map[string]int {
	counts := map[string]int{}
	var walk func([]Block)
	walk = func(list []Block) {
		for _, blk := range list {
			if IsRichBlock(blk.T) {
				counts[blk.T]++
			}
			if len(blk.Kids) > 0 {
				walk(blk.Kids)
			}
		}
	}
	walk(blocks)
	return counts
}

func ensureFreshBlockIDs(blk *Block, used map[string]bool, seed string) {
	if blk.ID == "" || used[blk.ID] {
		blk.ID = allocateFreshID(used, seed)
	}
	used[blk.ID] = true
	for i := range blk.Kids {
		ensureFreshBlockIDs(&blk.Kids[i], used, seed+"_"+strconv.Itoa(i))
	}
}

func allocateFreshID(used map[string]bool, seed string) string {
	for n := 0; ; n++ {
		sum := sha256.Sum256([]byte(seed + ":" + strconv.Itoa(n)))
		cand := "b_" + hex.EncodeToString(sum[:4])
		if !used[cand] {
			return cand
		}
	}
}

type topLevelSegment struct {
	first int
	last  int
	text  string
}

func exportTopLevelSegments(blocks []Block) []topLevelSegment {
	var out []topLevelSegment
	for i := 0; i < len(blocks); i++ {
		if blocks[i].T == BlockTodo {
			first := i
			var lines []string
			for i < len(blocks) && blocks[i].T == BlockTodo {
				lines = append(lines, exportTodo(blocks[i], 0))
				i++
			}
			i--
			out = append(out, topLevelSegment{first: first, last: i, text: strings.Join(lines, "\n")})
			continue
		}
		if rendered := exportBlock(blocks[i], 0); rendered != "" {
			out = append(out, topLevelSegment{first: i, last: i, text: rendered})
		}
	}
	return out
}

func joinSegments(segs []topLevelSegment) string {
	parts := make([]string, len(segs))
	for i, s := range segs {
		parts[i] = s.text
	}
	return strings.Join(parts, "\n\n")
}

func PlanDocDiff(from, to Doc) []Op {
	if !rawJSONMapsEqual(from.Extra, to.Extra) {
		return nil
	}
	fromPageExtra := map[string]json.RawMessage(nil)
	fromWidth := ""
	if from.Page != nil {
		fromWidth = from.Page.Width
		fromPageExtra = from.Page.Extra
	}
	toPageExtra := map[string]json.RawMessage(nil)
	toWidth := ""
	if to.Page != nil {
		toWidth = to.Page.Width
		toPageExtra = to.Page.Extra
	}
	if !rawJSONMapsEqual(fromPageExtra, toPageExtra) {
		return nil
	}

	var pageOps []Op
	if fromWidth != toWidth {
		var val json.RawMessage
		if toWidth != "" {
			val = mustRawJSON(toWidth)
		}
		pageOps = append(pageOps, Op{Op: OpSetAttr, Key: "page.width", Value: val})
	}

	prefix := 0
	for prefix < len(from.Blocks) && prefix < len(to.Blocks) && blocksEqualCanonical(from.Blocks[prefix], to.Blocks[prefix]) {
		prefix++
	}
	fromEnd, toEnd := len(from.Blocks), len(to.Blocks)
	for fromEnd > prefix && toEnd > prefix && blocksEqualCanonical(from.Blocks[fromEnd-1], to.Blocks[toEnd-1]) {
		fromEnd--
		toEnd--
	}

	if prefix == fromEnd && prefix == toEnd {
		if len(pageOps) == 0 {
			return nil
		}
		if applied, committed, err := ApplyOps(from, pageOps); err == nil && docsEqualCanonical(applied, to) {
			return committed
		}
		return nil
	}

	oldMid := from.Blocks[prefix:fromEnd]
	newMid := to.Blocks[prefix:toEnd]
	common := min(len(oldMid), len(newMid))
	inPlace := make([]bool, common)
	for k := range common {
		if oldMid[k].ID != "" && oldMid[k].ID == newMid[k].ID {
			inPlace[k] = true
		}
	}

	buildOps := func(allowInPlace bool) []Op {
		ops := append([]Op(nil), pageOps...)
		for i := len(oldMid) - 1; i >= 0; i-- {
			if allowInPlace && i < common && inPlace[i] {
				continue
			}
			ops = append(ops, Op{Op: OpDelete, BlockID: oldMid[i].ID})
		}
		if allowInPlace {
			for k := range common {
				if !inPlace[k] || blocksEqualCanonical(oldMid[k], newMid[k]) {
					continue
				}
				if op, ok := plainTextSpliceOp(oldMid[k], newMid[k]); ok {
					ops = append(ops, op)
				} else {
					blk := CloneBlock(newMid[k])
					ops = append(ops, Op{Op: OpReplace, BlockID: oldMid[k].ID, Block: &blk})
				}
			}
		}
		for k := range newMid {
			if allowInPlace && k < common && inPlace[k] {
				continue
			}
			blk := CloneBlock(newMid[k])
			ops = append(ops, Op{Op: OpInsert, ParentID: "", Index: prefix + k, Block: &blk})
		}
		return ops
	}

	candidate := buildOps(true)
	if applied, committed, err := ApplyOps(from, candidate); err == nil && docsEqualCanonical(applied, to) {
		return committed
	}
	fallback := buildOps(false)
	if applied, committed, err := ApplyOps(from, fallback); err == nil && docsEqualCanonical(applied, to) {
		return committed
	}
	return nil
}

func blocksEqualCanonical(a, b Block) bool {
	if a.ID != b.ID || a.T != b.T {
		return false
	}
	ab, errA := MarshalCanonical(Doc{V: SchemaVersion, Blocks: []Block{a}})
	bb, errB := MarshalCanonical(Doc{V: SchemaVersion, Blocks: []Block{b}})
	return errA == nil && errB == nil && string(ab) == string(bb)
}

func docsEqualCanonical(a, b Doc) bool {
	ab, errA := MarshalCanonical(a)
	bb, errB := MarshalCanonical(b)
	return errA == nil && errB == nil && string(ab) == string(bb)
}

func rawJSONMapsEqual(a, b map[string]json.RawMessage) bool {
	if len(a) != len(b) {
		return false
	}
	for k, va := range a {
		vb, ok := b[k]
		if !ok || string(va) != string(vb) {
			return false
		}
	}
	return true
}

func isPlainRuns(runs []Run) bool {
	for _, r := range runs {
		if len(r.Marks) > 0 {
			return false
		}
	}
	return true
}

func plainTextSpliceOp(oldBlk, newBlk Block) (Op, bool) {
	if oldBlk.T != newBlk.T || len(oldBlk.Kids) > 0 || len(newBlk.Kids) > 0 {
		return Op{}, false
	}
	if !rawJSONMapsEqual(oldBlk.Attrs, newBlk.Attrs) || !rawJSONMapsEqual(oldBlk.Extra, newBlk.Extra) {
		return Op{}, false
	}
	if !isPlainRuns(oldBlk.C) || !isPlainRuns(newBlk.C) {
		return Op{}, false
	}
	oldText := RunsPlainText(oldBlk.C)
	newText := RunsPlainText(newBlk.C)
	if oldText == newText {
		return Op{}, false
	}
	start := 0
	for start < len(oldText) && start < len(newText) && oldText[start] == newText[start] {
		start++
	}
	for start > 0 && (!isUTF8Start(oldText, start) || !isUTF8Start(newText, start)) {
		start--
	}
	oldEnd, newEnd := len(oldText), len(newText)
	for oldEnd > start && newEnd > start && oldText[oldEnd-1] == newText[newEnd-1] {
		oldEnd--
		newEnd--
	}
	for (oldEnd < len(oldText) && !isUTF8Start(oldText, oldEnd)) || (newEnd < len(newText) && !isUTF8Start(newText, newEnd)) {
		oldEnd++
		newEnd++
	}
	return Op{
		Op:      OpSplice,
		BlockID: oldBlk.ID,
		At:      start,
		Del:     oldEnd - start,
		Ins:     newText[start:newEnd],
	}, true
}

func isUTF8Start(s string, idx int) bool {
	return idx == len(s) || (s[idx]&0xC0) != 0x80
}
