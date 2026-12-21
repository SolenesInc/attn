package attndoc

import (
	"encoding/json"
	"strconv"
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

func BlockCanonicalHash(b Block) string {
	raw, err := MarshalCanonical(Doc{V: SchemaVersion, Blocks: []Block{b}})
	if err != nil {
		return ""
	}
	return StampBytes(raw)
}
