package attndoc

import (
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
)

const AttrSyncConflict = "sync_conflict"

func MergeTwoWayConflict(primary, conflict Doc) (Doc, []string) {
	out := Doc{
		V: SchemaVersion,
	}
	if primary.Page != nil {
		p := &Page{Width: primary.Page.Width, Extra: cloneRawMap(primary.Page.Extra)}
		if !p.isEmpty() {
			out.Page = p
		}
	} else if conflict.Page != nil {
		p := &Page{Width: conflict.Page.Width, Extra: cloneRawMap(conflict.Page.Extra)}
		if !p.isEmpty() {
			out.Page = p
		}
	}
	if len(primary.Extra) > 0 || len(conflict.Extra) > 0 {
		out.Extra = make(map[string]json.RawMessage, len(primary.Extra)+len(conflict.Extra))
		for k, v := range conflict.Extra {
			out.Extra[k] = cloneRaw(v)
		}
		for k, v := range primary.Extra {
			out.Extra[k] = cloneRaw(v)
		}
	}

	usedIDs := make(map[string]struct{})
	collectAllBlockIDs(primary.Blocks, usedIDs)

	var conflictBlockIDs []string
	out.Blocks = mergeBlockLists(primary.Blocks, conflict.Blocks, usedIDs, &conflictBlockIDs)
	return out, conflictBlockIDs
}

func HasSyncConflict(doc Doc) bool {
	return blocksHaveSyncConflict(doc.Blocks)
}

func blocksHaveSyncConflict(blocks []Block) bool {
	for _, b := range blocks {
		if flagged, ok := b.AttrBool(AttrSyncConflict); ok && flagged {
			return true
		}
		if len(b.Kids) > 0 && blocksHaveSyncConflict(b.Kids) {
			return true
		}
	}
	return false
}

func mergeBlockLists(primary, conflict []Block, usedIDs map[string]struct{}, conflictIDs *[]string) []Block {
	pIdx := make(map[string]int, len(primary))
	for i, b := range primary {
		pIdx[b.ID] = i
	}
	cIdx := make(map[string]int, len(conflict))
	for j, b := range conflict {
		cIdx[b.ID] = j
	}

	emittedConflict := make([]bool, len(conflict))
	out := make([]Block, 0, len(primary)+len(conflict))
	cCursor := 0

	emitConflictOnly := func(b Block) {
		cp := CloneBlock(b)
		assignFreshCollisions(&cp, usedIDs, "_sync")
		out = append(out, cp)
	}

	mergeShared := func(pb, cb Block) {
		if blocksEqualIgnoringConflictFlag(pb, cb) {
			out = append(out, CloneBlock(pb))
			return
		}
		if canMergeContainer(pb, cb) {
			merged := CloneBlock(pb)
			merged.Kids = mergeBlockLists(pb.Kids, cb.Kids, usedIDs, conflictIDs)
			out = append(out, merged)
			return
		}
		out = append(out, CloneBlock(pb))
		conflictCopy := CloneBlock(cb)
		conflictCopy.ID = allocUniqueID(cb.ID, "_conflict", usedIDs)
		usedIDs[conflictCopy.ID] = struct{}{}
		for i := range conflictCopy.Kids {
			assignFreshCollisions(&conflictCopy.Kids[i], usedIDs, "_conflict")
		}
		if conflictCopy.Attrs == nil {
			conflictCopy.Attrs = map[string]json.RawMessage{}
		}
		conflictCopy.Attrs[AttrSyncConflict] = mustRawJSON(true)
		*conflictIDs = append(*conflictIDs, conflictCopy.ID)
		out = append(out, conflictCopy)
	}

	for _, pb := range primary {
		cj, inConflict := cIdx[pb.ID]
		if !inConflict {
			out = append(out, CloneBlock(pb))
			continue
		}
		if cj >= cCursor {
			for k := cCursor; k < cj; k++ {
				if emittedConflict[k] {
					continue
				}
				if _, inPrimary := pIdx[conflict[k].ID]; !inPrimary {
					emitConflictOnly(conflict[k])
					emittedConflict[k] = true
				}
			}
			cCursor = cj + 1
		}
		if !emittedConflict[cj] {
			mergeShared(pb, conflict[cj])
			emittedConflict[cj] = true
		}
	}

	for k := range conflict {
		if emittedConflict[k] {
			continue
		}
		if _, inPrimary := pIdx[conflict[k].ID]; !inPrimary {
			emitConflictOnly(conflict[k])
			emittedConflict[k] = true
		}
	}

	return out
}

func blocksEqualIgnoringConflictFlag(a, b Block) bool {
	return BlockCanonicalHash(stripConflictAttr(a)) == BlockCanonicalHash(stripConflictAttr(b))
}

func stripConflictAttr(b Block) Block {
	cp := CloneBlock(b)
	delete(cp.Attrs, AttrSyncConflict)
	if len(cp.Attrs) == 0 {
		cp.Attrs = nil
	}
	for i := range cp.Kids {
		cp.Kids[i] = stripConflictAttr(cp.Kids[i])
	}
	return cp
}

func canMergeContainer(a, b Block) bool {
	if a.T != b.T {
		return false
	}
	switch a.T {
	case BlockBullet, BlockOrdered, BlockQuote, BlockCallout, BlockToggle, BlockColumns, BlockColumn, BlockTable:
	default:
		return false
	}
	ah := CloneBlock(a)
	ah.Kids = nil
	delete(ah.Attrs, AttrSyncConflict)
	if len(ah.Attrs) == 0 {
		ah.Attrs = nil
	}
	bh := CloneBlock(b)
	bh.Kids = nil
	delete(bh.Attrs, AttrSyncConflict)
	if len(bh.Attrs) == 0 {
		bh.Attrs = nil
	}
	return BlockCanonicalHash(ah) == BlockCanonicalHash(bh)
}

func collectAllBlockIDs(blocks []Block, out map[string]struct{}) {
	for _, b := range blocks {
		if b.ID != "" {
			out[b.ID] = struct{}{}
		}
		if len(b.Kids) > 0 {
			collectAllBlockIDs(b.Kids, out)
		}
	}
}

func assignFreshCollisions(b *Block, used map[string]struct{}, suffix string) {
	if b.ID == "" {
		b.ID = "b_block"
	}
	if _, exists := used[b.ID]; exists {
		b.ID = allocUniqueID(b.ID, suffix, used)
	}
	used[b.ID] = struct{}{}
	for i := range b.Kids {
		assignFreshCollisions(&b.Kids[i], used, suffix)
	}
}

func allocUniqueID(base, suffix string, used map[string]struct{}) string {
	cand := base + suffix
	if _, exists := used[cand]; !exists {
		return cand
	}
	for n := 2; ; n++ {
		cand = base + suffix + strconv.Itoa(n)
		if _, exists := used[cand]; !exists {
			return cand
		}
	}
}

func UnifiedDiff(before, after, path string) string {
	if before == after {
		return ""
	}
	aLines := splitLinesPreserve(before)
	bLines := splitLinesPreserve(after)
	ops := diffLineOps(aLines, bLines)

	var out strings.Builder
	fmt.Fprintf(&out, "--- a/%s\n+++ b/%s\n", path, path)

	const ctx = 3
	type hunk struct{ start, end int }
	var hunks []hunk
	for i, op := range ops {
		if op.kind == '=' {
			continue
		}
		s := max(0, i-ctx)
		e := min(len(ops), i+ctx+1)
		if len(hunks) > 0 && s <= hunks[len(hunks)-1].end {
			hunks[len(hunks)-1].end = e
		} else {
			hunks = append(hunks, hunk{start: s, end: e})
		}
	}

	for _, h := range hunks {
		aStart, bStart := 1, 1
		for i := 0; i < h.start; i++ {
			if ops[i].kind == '=' || ops[i].kind == '-' {
				aStart++
			}
			if ops[i].kind == '=' || ops[i].kind == '+' {
				bStart++
			}
		}
		aCount, bCount := 0, 0
		for i := h.start; i < h.end; i++ {
			if ops[i].kind == '=' || ops[i].kind == '-' {
				aCount++
			}
			if ops[i].kind == '=' || ops[i].kind == '+' {
				bCount++
			}
		}
		fmt.Fprintf(&out, "@@ -%d,%d +%d,%d @@\n", aStart, aCount, bStart, bCount)
		for i := h.start; i < h.end; i++ {
			prefix := " "
			switch ops[i].kind {
			case '-':
				prefix = "-"
			case '+':
				prefix = "+"
			}
			line := strings.TrimSuffix(strings.TrimSuffix(ops[i].line, "\n"), "\r")
			out.WriteString(prefix)
			out.WriteString(line)
			out.WriteByte('\n')
		}
	}
	return out.String()
}

type lineOp struct {
	kind byte
	line string
}

func splitLinesPreserve(s string) []string {
	if s == "" {
		return nil
	}
	return strings.SplitAfter(s, "\n")
}

// Tripwire bounding LCS matrix memory at ~16 MiB (2000*2000*4 bytes) for large-file diffs.
const maxLCSMatrixLines = 2000

func diffLineOps(a, b []string) []lineOp {
	prefix := 0
	for prefix < len(a) && prefix < len(b) && a[prefix] == b[prefix] {
		prefix++
	}
	suffix := 0
	for suffix < len(a)-prefix && suffix < len(b)-prefix && a[len(a)-1-suffix] == b[len(b)-1-suffix] {
		suffix++
	}

	var ops []lineOp
	for i := range prefix {
		ops = append(ops, lineOp{kind: '=', line: a[i]})
	}

	am := a[prefix : len(a)-suffix]
	bm := b[prefix : len(b)-suffix]

	if len(am)*len(bm) > maxLCSMatrixLines*maxLCSMatrixLines {
		for _, l := range am {
			ops = append(ops, lineOp{kind: '-', line: l})
		}
		for _, l := range bm {
			ops = append(ops, lineOp{kind: '+', line: l})
		}
	} else {
		n, m := len(am), len(bm)
		dp := make([]int, (n+1)*(m+1))
		stride := m + 1
		for i := n - 1; i >= 0; i-- {
			for j := m - 1; j >= 0; j-- {
				if am[i] == bm[j] {
					dp[i*stride+j] = dp[(i+1)*stride+(j+1)] + 1
				} else {
					dp[i*stride+j] = max(dp[(i+1)*stride+j], dp[i*stride+(j+1)])
				}
			}
		}
		i, j := 0, 0
		for i < n && j < m {
			if am[i] == bm[j] {
				ops = append(ops, lineOp{kind: '=', line: am[i]})
				i++
				j++
			} else if dp[(i+1)*stride+j] >= dp[i*stride+(j+1)] {
				ops = append(ops, lineOp{kind: '-', line: am[i]})
				i++
			} else {
				ops = append(ops, lineOp{kind: '+', line: bm[j]})
				j++
			}
		}
		for ; i < n; i++ {
			ops = append(ops, lineOp{kind: '-', line: am[i]})
		}
		for ; j < m; j++ {
			ops = append(ops, lineOp{kind: '+', line: bm[j]})
		}
	}

	for i := len(a) - suffix; i < len(a); i++ {
		ops = append(ops, lineOp{kind: '=', line: a[i]})
	}
	return ops
}
