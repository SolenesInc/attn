package attndoc

import (
	"bytes"
	"encoding/json"
	"slices"
	"strconv"
	"strings"
)

type restoreLeaf struct {
	block       Block
	exported    string
	plain       string
	toggleID    string
	toggleAttr  map[string]json.RawMessage
	toggleHead  bool
	columnsID   string
	columnsAttr map[string]json.RawMessage
	colID       string
	colAttr     map[string]json.RawMessage
}

func (l restoreLeaf) containerID() string {
	if l.columnsID != "" {
		return l.columnsID
	}
	return l.toggleID
}

type restoredItem struct {
	block Block
	leaf  *restoreLeaf
}

func RestoreFromSnapshot(currentMD string, snapshot Doc, exportedMD string) Doc {
	if StampBytes([]byte(currentMD)) == StampBytes([]byte(exportedMD)) {
		return CloneDoc(snapshot)
	}

	current := ImportMarkdown(currentMD)
	leaves := projectSnapshotLeaves(snapshot.Blocks)
	matchedIdx := matchCurrentToLeaves(current.Blocks, leaves)

	items := make([]restoredItem, 0, len(current.Blocks))
	for i, cur := range current.Blocks {
		li := matchedIdx[i]
		if li < 0 {
			items = append(items, restoredItem{block: cur})
			continue
		}
		leaf := leaves[li]
		merged := mergeRestoredBlock(cur, leaf.block)
		items = append(items, restoredItem{block: merged, leaf: &leaves[li]})
	}

	runs := containerRuns(matchedIdx, leaves)
	outBlocks := make([]Block, 0, len(items))
	for i := 0; i < len(items); {
		if leaf := items[i].leaf; leaf != nil {
			if run, ok := runs[leaf.containerID()]; ok && run.start == i {
				if leaf.columnsID != "" {
					outBlocks = append(outBlocks, restoreColumns(items[run.start:run.end+1]))
				} else {
					outBlocks = append(outBlocks, restoreToggle(items[run.start:run.end+1]))
				}
				i = run.end + 1
				continue
			}
		}
		outBlocks = append(outBlocks, items[i].block)
		i++
	}

	out := Doc{
		V:      SchemaVersion,
		Blocks: outBlocks,
	}
	if snapshot.Page != nil {
		p := &Page{Width: snapshot.Page.Width, Extra: cloneRawMap(snapshot.Page.Extra)}
		if !p.isEmpty() {
			out.Page = p
		}
	}
	out.Extra = cloneRawMap(snapshot.Extra)
	delete(out.Extra, extraFrontmatter)
	if fm, ok := current.Extra[extraFrontmatter]; ok {
		if out.Extra == nil {
			out.Extra = map[string]json.RawMessage{}
		}
		out.Extra[extraFrontmatter] = cloneRaw(fm)
	}
	ensureUniqueDocIDs(&out)
	dropStaleSources(out.Blocks, currentMD)
	return out
}

func dropStaleSources(blocks []Block, md string) {
	for i := range blocks {
		if source, _, ok := keptSourceOf(blocks[i:]); ok && !strings.Contains(md, source) {
			delete(blocks[i].Extra, extraKeptSource)
		}
		dropStaleSources(blocks[i].Kids, md)
	}
}

func LosesNestedContainer(snapshot, restored Doc) bool {
	kept := map[string]bool{}
	var collect func([]Block)
	collect = func(blocks []Block) {
		for _, block := range blocks {
			kept[block.ID] = true
			collect(block.Kids)
		}
	}
	collect(restored.Blocks)

	var lost func(blocks []Block, inside bool) bool
	lost = func(blocks []Block, inside bool) bool {
		for _, b := range blocks {
			if inside && (b.T == BlockToggle || b.T == BlockColumns) && !kept[b.ID] {
				return true
			}
			if b.T == BlockColumns {
				for _, col := range b.Kids {
					if lost(col.Kids, true) {
						return true
					}
				}
				continue
			}
			if lost(b.Kids, true) {
				return true
			}
		}
		return false
	}
	return lost(snapshot.Blocks, false)
}

func HoldsMoreThanMarkdown(doc Doc, md string) bool {
	held, heldErr := contentWithoutIdentity(doc)
	plain, plainErr := contentWithoutIdentity(ImportMarkdown(md))
	return heldErr != nil || plainErr != nil || !bytes.Equal(held, plain)
}

func contentWithoutIdentity(doc Doc) ([]byte, error) {
	doc = CloneDoc(doc)
	var strip func([]Block)
	strip = func(blocks []Block) {
		for i := range blocks {
			blocks[i].ID = "_"
			blocks[i].C = coalesceRuns(blocks[i].C)
			delete(blocks[i].Extra, extraKeptSource)
			strip(blocks[i].Kids)
		}
	}
	strip(doc.Blocks)
	return MarshalCanonical(doc)
}

type memberRun struct {
	start int
	end   int
}

func containerRuns(matched []int, leaves []restoreLeaf) map[string]memberRun {
	containerAt := func(i int) string {
		if matched[i] < 0 {
			return ""
		}
		return leaves[matched[i]].containerID()
	}

	ordered := inOrderMatches(matched, func(i int) bool { return containerAt(i) != "" })
	anchored := map[string]memberRun{}
	longest := map[string]memberRun{}
	titleAt := map[string]int{}
	var run memberRun
	runID := ""
	for i, li := range matched {
		if li < 0 {
			continue
		}
		id := containerAt(i)
		if id != runID {
			run, runID = memberRun{start: i}, id
		}
		if id == "" {
			continue
		}
		if leaves[li].toggleHead {
			titleAt[id] = i
		}
		run.end = i
		if best, ok := longest[id]; !ok || run.end-run.start > best.end-best.start {
			longest[id] = run
		}
		if ordered[i] {
			span, ok := anchored[id]
			if !ok {
				span.start = i
			}
			span.end = i
			anchored[id] = span
		}
	}

	for id, span := range longest {
		if inOrder, ok := anchored[id]; ok {
			span = inOrder
		}
		if title, ok := titleAt[id]; ok {
			span = memberRun{start: title, end: max(title, span.end)}
		} else {
			for span.start > 0 && containerAt(span.start-1) == id {
				span.start--
			}
		}
		for span.end+1 < len(matched) && containerAt(span.end+1) == id {
			span.end++
		}
		for other, title := range titleAt {
			if other != id && title > span.start && title <= span.end {
				span.end = title - 1
			}
		}
		longest[id] = span
	}
	return longest
}

func inOrderMatches(matched []int, isMember func(int) bool) []bool {
	score := make([]int, len(matched))
	before := make([]int, len(matched))
	last := -1
	for i, li := range matched {
		if li < 0 {
			continue
		}
		weight := len(matched) + 1
		if isMember(i) {
			weight++
		}
		score[i], before[i] = weight, -1
		for j := range i {
			if matched[j] >= 0 && matched[j] < li && score[j]+weight > score[i] {
				score[i], before[i] = score[j]+weight, j
			}
		}
		if last < 0 || score[i] > score[last] {
			last = i
		}
	}
	ordered := make([]bool, len(matched))
	for i := last; i >= 0; i = before[i] {
		ordered[i] = true
	}
	return ordered
}

func restoreColumns(items []restoredItem) Block {
	head := items[0].leaf
	var cols []Block
	opened := map[string]bool{}
	for _, it := range items {
		if it.leaf != nil && it.leaf.columnsID == head.columnsID && !opened[it.leaf.colID] {
			opened[it.leaf.colID] = true
			cols = append(cols, Block{ID: it.leaf.colID, T: BlockColumn, Attrs: cloneRawMap(it.leaf.colAttr)})
		}
		cols[len(cols)-1].Kids = append(cols[len(cols)-1].Kids, it.block)
	}
	return Block{ID: head.columnsID, T: BlockColumns, Attrs: cloneRawMap(head.columnsAttr), Kids: cols}
}

func restoreToggle(items []restoredItem) Block {
	head := items[0].leaf
	toggle := Block{ID: head.toggleID, T: BlockToggle, Attrs: cloneRawMap(head.toggleAttr)}
	if head.toggleHead {
		toggle.C = stripOuterBold(items[0].block.C)
		items = items[1:]
	}
	for _, it := range items {
		toggle.Kids = append(toggle.Kids, it.block)
	}
	return toggle
}

func projectSnapshotLeaves(blocks []Block) []restoreLeaf {
	var out []restoreLeaf
	for _, blk := range blocks {
		switch blk.T {
		case BlockColumns:
			for _, col := range blk.Kids {
				if col.T != BlockColumn {
					out = append(out, restoreLeaf{
						block:    col,
						exported: strings.TrimSpace(exportBlock(col, 0)),
						plain:    strings.TrimSpace(blockPlainText(col)),
					})
					continue
				}
				for _, kid := range col.Kids {
					out = append(out, restoreLeaf{
						block:       kid,
						exported:    strings.TrimSpace(exportBlock(kid, 0)),
						plain:       strings.TrimSpace(blockPlainText(kid)),
						columnsID:   blk.ID,
						columnsAttr: blk.Attrs,
						colID:       col.ID,
						colAttr:     col.Attrs,
					})
				}
			}
		case BlockToggle:
			if summary := exportSingleLineRuns(blk.C); summary != "" {
				headBlock := Block{
					ID: blk.ID + "_summary",
					T:  BlockParagraph,
					C:  []Run{{Text: RunsPlainText(blk.C), Marks: []Mark{{Tag: MarkBold}}}},
				}
				out = append(out, restoreLeaf{
					block:      headBlock,
					exported:   "**" + summary + "**",
					plain:      strings.TrimSpace(RunsPlainText(blk.C)),
					toggleID:   blk.ID,
					toggleAttr: blk.Attrs,
					toggleHead: true,
				})
			}
			for _, kid := range blk.Kids {
				out = append(out, restoreLeaf{
					block:      kid,
					exported:   strings.TrimSpace(exportBlock(kid, 0)),
					plain:      strings.TrimSpace(blockPlainText(kid)),
					toggleID:   blk.ID,
					toggleAttr: blk.Attrs,
				})
			}
		default:
			out = append(out, restoreLeaf{
				block:    blk,
				exported: strings.TrimSpace(exportBlock(blk, 0)),
				plain:    strings.TrimSpace(blockPlainText(blk)),
			})
		}
	}
	return out
}

func matchCurrentToLeaves(current []Block, leaves []restoreLeaf) []int {
	matched := make([]int, len(current))
	for i := range matched {
		matched[i] = -1
	}
	usedLeaf := make([]bool, len(leaves))
	curExport := make([]string, len(current))
	curPlain := make([]string, len(current))
	for i, blk := range current {
		curExport[i] = strings.TrimSpace(exportBlock(blk, 0))
		curPlain[i] = strings.TrimSpace(blockPlainText(blk))
	}

	assign := func(i, j int) {
		matched[i] = j
		usedLeaf[j] = true
	}

	leafCursor := 0
	for i, blk := range current {
		for n := range len(leaves) {
			j := (leafCursor + n) % len(leaves)
			if !usedLeaf[j] && leaves[j].block.T == blk.T && leaves[j].exported == curExport[i] && curExport[i] != "" {
				assign(i, j)
				leafCursor = j + 1
				break
			}
		}
	}

	assignMostSimilar := func(i, from, to int) {
		bestIdx := -1
		bestScore := 0.0
		for j := from; j < to; j++ {
			if usedLeaf[j] || leaves[j].block.T != current[i].T || leaves[j].toggleHead && !allBold(current[i].C) {
				continue
			}
			score := blockSimilarity(current[i], curPlain[i], leaves[j].block, leaves[j].plain)
			if score > bestScore {
				bestScore = score
				bestIdx = j
			}
		}
		if bestIdx >= 0 && bestScore >= 0.35 {
			assign(i, bestIdx)
		}
	}

	for i := range current {
		if matched[i] >= 0 {
			continue
		}
		minLeaf := 0
		for prev := i - 1; prev >= 0; prev-- {
			if matched[prev] >= 0 {
				minLeaf = matched[prev] + 1
				break
			}
		}
		maxLeaf := len(leaves)
		for next := i + 1; next < len(current); next++ {
			if matched[next] >= 0 {
				maxLeaf = matched[next]
				break
			}
		}
		assignMostSimilar(i, minLeaf, maxLeaf)
	}

	for i := range current {
		if matched[i] < 0 {
			assignMostSimilar(i, 0, len(leaves))
		}
	}

	return matched
}

func blockSimilarity(cur Block, curPlain string, snap Block, snapPlain string) float64 {
	if cur.T != snap.T {
		return 0
	}
	if cur.T == BlockTable {
		return tableHeaderSimilarity(cur, snap)
	}
	if cur.T == BlockImage {
		curSrc, _ := cur.AttrString("src")
		snapSrc, _ := snap.AttrString("src")
		if curSrc != "" && curSrc == snapSrc {
			return 1.0
		}
		return 0
	}
	if curPlain == "" && snapPlain == "" {
		return 0.5
	}
	if curPlain == snapPlain {
		return 1.0
	}
	return tokenOverlapScore(curPlain, snapPlain)
}

func tableHeaderSimilarity(cur, snap Block) float64 {
	if len(cur.Kids) == 0 || len(snap.Kids) == 0 {
		return 0
	}
	curHdr := strings.TrimSpace(blockPlainText(cur.Kids[0]))
	snapHdr := strings.TrimSpace(blockPlainText(snap.Kids[0]))
	if curHdr != "" && curHdr == snapHdr {
		return 1.0
	}
	return tokenOverlapScore(curHdr, snapHdr)
}

func tokenOverlapScore(a, b string) float64 {
	ta := strings.Fields(strings.ToLower(a))
	tb := strings.Fields(strings.ToLower(b))
	if len(ta) == 0 || len(tb) == 0 {
		return 0
	}
	setB := make(map[string]int, len(tb))
	for _, w := range tb {
		setB[w]++
	}
	common := 0
	for _, w := range ta {
		if setB[w] > 0 {
			common++
			setB[w]--
		}
	}
	denom := max(len(ta), len(tb))
	return float64(common) / float64(denom)
}

func mergeRestoredBlock(cur, snap Block) Block {
	if cur.T == snap.T && strings.TrimSpace(exportBlock(cur, 0)) == strings.TrimSpace(exportBlock(snap, 0)) {
		return CloneBlock(snap)
	}
	switch cur.T {
	case BlockTable:
		if snap.T == BlockTable {
			return mergeRestoredTable(cur, snap)
		}
	case BlockImage:
		if snap.T == BlockImage {
			merged := CloneBlock(cur)
			merged.ID = snap.ID
			curSrc, _ := cur.AttrString("src")
			snapSrc, _ := snap.AttrString("src")
			if curSrc == snapSrc {
				if merged.Attrs == nil {
					merged.Attrs = map[string]json.RawMessage{}
				}
				for _, k := range []string{"width", "caption"} {
					if raw, ok := snap.Attrs[k]; ok {
						merged.Attrs[k] = cloneRaw(raw)
					}
				}
			}
			return merged
		}
	case BlockCallout:
		if snap.T == BlockCallout {
			merged := CloneBlock(cur)
			merged.ID = snap.ID
			merged.Kids = mergeRestoredKids(cur.Kids, snap.Kids)
			return merged
		}
	case BlockQuote:
		if snap.T == BlockQuote {
			merged := CloneBlock(cur)
			merged.ID = snap.ID
			merged.Kids = mergeRestoredKids(cur.Kids, snap.Kids)
			return merged
		}
	}

	merged := CloneBlock(cur)
	merged.ID = snap.ID
	for k, v := range snap.Attrs {
		if k == "checked" || k == "level" || k == "lang" || k == "start" || k == "src" || k == "alt" || k == "tone" {
			continue
		}
		if merged.Attrs == nil {
			merged.Attrs = map[string]json.RawMessage{}
		}
		if _, exists := merged.Attrs[k]; !exists {
			merged.Attrs[k] = cloneRaw(v)
		}
	}
	return merged
}

func mergeRestoredKids(curKids, snapKids []Block) []Block {
	if len(curKids) == 0 {
		return nil
	}
	leaves := make([]restoreLeaf, len(snapKids))
	for i, s := range snapKids {
		leaves[i] = restoreLeaf{
			block:    s,
			exported: strings.TrimSpace(exportBlock(s, 0)),
			plain:    strings.TrimSpace(blockPlainText(s)),
		}
	}
	matched := matchCurrentToLeaves(curKids, leaves)
	out := make([]Block, len(curKids))
	for i, cur := range curKids {
		if matched[i] >= 0 {
			out[i] = mergeRestoredBlock(cur, snapKids[matched[i]])
		} else {
			out[i] = CloneBlock(cur)
		}
	}
	return out
}

func mergeRestoredTable(cur, snap Block) Block {
	merged := CloneBlock(cur)
	merged.ID = snap.ID

	snapOrder, _ := snap.AttrStringSlice("col_order")
	curOrder, _ := cur.AttrStringSlice("col_order")
	if len(snapOrder) == 0 || len(curOrder) == 0 {
		return merged
	}

	snapCols := map[string]map[string]any{}
	if raw, ok := snap.Attrs["cols"]; ok {
		_ = json.Unmarshal(raw, &snapCols)
	}
	curCols := map[string]map[string]any{}
	if raw, ok := cur.Attrs["cols"]; ok {
		_ = json.Unmarshal(raw, &curCols)
	}

	snapHdrText := tableHeaderTexts(snap, snapOrder)
	curHdrText := tableHeaderTexts(cur, curOrder)

	usedSnapCol := make(map[string]bool, len(snapOrder))
	assignedCol := make(map[string]bool, len(snapOrder)+len(curOrder))
	mappedCols := make(map[string]map[string]any, len(curOrder))
	mappedOrder := make([]string, len(curOrder))
	curToSnapCol := make(map[string]string, len(curOrder))

	for i, curCID := range curOrder {
		if curHdrText[curCID] == "" {
			continue
		}
		for _, sc := range snapOrder {
			if !usedSnapCol[sc] && snapHdrText[sc] == curHdrText[curCID] {
				usedSnapCol[sc] = true
				assignedCol[sc] = true
				mappedOrder[i] = sc
				curToSnapCol[curCID] = sc
				colAttr := map[string]any{}
				for k, v := range snapCols[sc] {
					colAttr[k] = v
				}
				if align, ok := curCols[curCID]["align"]; ok {
					colAttr["align"] = align
				}
				mappedCols[sc] = colAttr
				break
			}
		}
	}

	for i, curCID := range curOrder {
		if mappedOrder[i] != "" {
			continue
		}
		if i < len(snapOrder) && !usedSnapCol[snapOrder[i]] {
			sc := snapOrder[i]
			usedSnapCol[sc] = true
			assignedCol[sc] = true
			mappedOrder[i] = sc
			curToSnapCol[curCID] = sc
			colAttr := map[string]any{}
			for k, v := range snapCols[sc] {
				colAttr[k] = v
			}
			if align, ok := curCols[curCID]["align"]; ok {
				colAttr["align"] = align
			}
			mappedCols[sc] = colAttr
		}
	}

	nextFreshCol := 1
	for i, curCID := range curOrder {
		if mappedOrder[i] != "" {
			continue
		}
		fresh := curCID
		if assignedCol[fresh] {
			for {
				cand := "c" + strconv.Itoa(nextFreshCol)
				nextFreshCol++
				if !assignedCol[cand] {
					fresh = cand
					break
				}
			}
		}
		assignedCol[fresh] = true
		mappedOrder[i] = fresh
		curToSnapCol[curCID] = fresh
		colAttr := map[string]any{}
		for k, v := range curCols[curCID] {
			colAttr[k] = v
		}
		mappedCols[fresh] = colAttr
	}

	merged.Attrs["col_order"] = mustRawJSON(mappedOrder)
	merged.Attrs["cols"] = mustRawJSON(mappedCols)

	usedSnapRow := make([]bool, len(snap.Kids))
	for rIdx := range merged.Kids {
		row := &merged.Kids[rIdx]
		matchedSnapRow := -1
		curRowPlain := strings.TrimSpace(blockPlainText(*row))
		for srIdx, sRow := range snap.Kids {
			if usedSnapRow[srIdx] {
				continue
			}
			if strings.TrimSpace(blockPlainText(sRow)) == curRowPlain {
				matchedSnapRow = srIdx
				usedSnapRow[srIdx] = true
				break
			}
		}
		if matchedSnapRow < 0 && rIdx < len(snap.Kids) && !usedSnapRow[rIdx] {
			isHdrCur, _ := row.AttrBool("header")
			isHdrSnap, _ := snap.Kids[rIdx].AttrBool("header")
			if isHdrCur == isHdrSnap {
				matchedSnapRow = rIdx
				usedSnapRow[rIdx] = true
			}
		}
		if matchedSnapRow >= 0 {
			row.ID = snap.Kids[matchedSnapRow].ID
		}

		snapCellsByCol := map[string]Block{}
		if matchedSnapRow >= 0 {
			for _, sc := range snap.Kids[matchedSnapRow].Kids {
				if cid, ok := sc.AttrString("col"); ok {
					snapCellsByCol[cid] = sc
				}
			}
		}

		for cIdx := range row.Kids {
			cell := &row.Kids[cIdx]
			curCID, _ := cell.AttrString("col")
			targetCID := curToSnapCol[curCID]
			if targetCID == "" {
				targetCID = curCID
			}
			if cell.Attrs == nil {
				cell.Attrs = map[string]json.RawMessage{}
			}
			cell.Attrs["col"] = mustRawJSON(targetCID)
			if snapCell, ok := snapCellsByCol[targetCID]; ok {
				cell.ID = snapCell.ID
				if formatTableCell(cell.C) == formatTableCell(snapCell.C) {
					cell.C = CloneBlock(snapCell).C
				}
			}
		}
	}

	return merged
}

func tableHeaderTexts(tbl Block, colOrder []string) map[string]string {
	out := make(map[string]string, len(colOrder))
	if len(tbl.Kids) == 0 {
		return out
	}
	first := tbl.Kids[0]
	if isHdr, _ := first.AttrBool("header"); !isHdr {
		return out
	}
	for idx, cell := range first.Kids {
		cid, _ := cell.AttrString("col")
		if cid == "" && idx < len(colOrder) {
			cid = colOrder[idx]
		}
		out[cid] = strings.TrimSpace(RunsPlainText(cell.C))
	}
	return out
}

func allBold(runs []Run) bool {
	for _, r := range runs {
		if !slices.ContainsFunc(r.Marks, func(m Mark) bool { return m.Tag == MarkBold }) {
			return false
		}
	}
	return true
}

func stripOuterBold(runs []Run) []Run {
	if len(runs) == 0 {
		return nil
	}
	if !allBold(runs) {
		return runs
	}
	out := make([]Run, len(runs))
	for i, r := range runs {
		var marks []Mark
		for _, m := range r.Marks {
			if m.Tag != MarkBold {
				marks = append(marks, m)
			}
		}
		out[i] = Run{Text: r.Text, Marks: marks}
	}
	return out
}

func blockPlainText(b Block) string {
	var parts []string
	collectPlainText([]Block{b}, &parts)
	return strings.Join(parts, "\n")
}

func cloneRawMap(in map[string]json.RawMessage) map[string]json.RawMessage {
	if len(in) == 0 {
		return nil
	}
	out := make(map[string]json.RawMessage, len(in))
	for k, v := range in {
		out[k] = cloneRaw(v)
	}
	return out
}

func ensureUniqueDocIDs(doc *Doc) {
	seen := make(map[string]struct{}, len(doc.Blocks)*2)
	var walk func([]Block)
	walk = func(blocks []Block) {
		for i := range blocks {
			id := blocks[i].ID
			if id == "" {
				id = "b_restored"
			}
			if _, dup := seen[id]; dup {
				id = allocUniqueID(id, "_r", seen)
			}
			blocks[i].ID = id
			seen[id] = struct{}{}
			if len(blocks[i].Kids) > 0 {
				walk(blocks[i].Kids)
			}
		}
	}
	walk(doc.Blocks)
}
