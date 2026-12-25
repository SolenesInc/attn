package attndoc

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"slices"
	"unicode/utf8"
)

type OpKind string

const (
	OpInsert  OpKind = "insert"
	OpDelete  OpKind = "delete"
	OpMove    OpKind = "move"
	OpSetAttr OpKind = "set_attr"
	OpReplace OpKind = "replace"
	OpSplice  OpKind = "splice"
	OpFormat  OpKind = "format"
	OpSplit   OpKind = "split"
	OpJoin    OpKind = "join"
)

const (
	FormatAdd    = "add"
	FormatRemove = "remove"
)

// Apply clamps an index to the number of blocks. A document has at most one block per byte.
const documentEnd = 1 << 30

var (
	ErrInvalidOp = errors.New("attndoc: invalid op")
	ErrMoveCycle = errors.New("attndoc: move would create a cycle")
)

type Op struct {
	Op             OpKind            `json:"op"`
	BlockID        string            `json:"block_id,omitempty"`
	ParentID       string            `json:"parent_id,omitempty"`
	Index          int               `json:"index,omitempty"`
	FromParentID   string            `json:"from_parent_id,omitempty"`
	FromIndex      *int              `json:"from_index,omitempty"`
	Block          *Block            `json:"block,omitempty"`
	Key            string            `json:"key,omitempty"`
	Value          json.RawMessage   `json:"value,omitempty"`
	At             int               `json:"at,omitempty"`
	Del            int               `json:"del,omitempty"`
	Ins            string            `json:"ins,omitempty"`
	Start          int               `json:"start,omitempty"`
	End            int               `json:"end,omitempty"`
	Mark           *Mark             `json:"mark,omitempty"`
	Mode           string            `json:"mode,omitempty"`
	NewID          string            `json:"new_id,omitempty"`
	NewType        string            `json:"new_type,omitempty"`
	TargetID       string            `json:"target_id,omitempty"`
	SourceID       string            `json:"source_id,omitempty"`
	TargetType     string            `json:"target_type,omitempty"`
	TargetLen      int               `json:"target_len,omitempty"`
	TargetMarkTags []string          `json:"target_mark_tags,omitempty"`
	TargetKidsLen  int               `json:"target_kids_len,omitempty"`
	Source         *Block            `json:"source,omitempty"`
	DeletedIDs     []string          `json:"deleted_ids,omitempty"`
	OldText        *string           `json:"old_text,omitempty"`
	OldTexts       map[string]string `json:"old_texts,omitempty"`
	SplitOff       []string          `json:"-"`
}

func ApplyOps(doc Doc, ops []Op) (Doc, []Op, error) {
	cur := CloneDoc(doc)
	if cur.V == 0 {
		cur.V = SchemaVersion
	}
	committed := make([]Op, 0, len(ops))
	for i, op := range ops {
		next, rec, err := applyOpInPlace(&cur, op)
		if err != nil {
			return Doc{}, nil, fmt.Errorf("op %d (%s): %w", i, op.Op, err)
		}
		cur = next
		committed = append(committed, rec)
	}
	return cur, committed, nil
}

func applyOpInPlace(doc *Doc, op Op) (Doc, Op, error) {
	switch op.Op {
	case OpInsert:
		if op.Block == nil || op.Block.ID == "" || op.Block.T == "" {
			return *doc, op, fmt.Errorf("%w: insert requires block with id and type", ErrInvalidOp)
		}
		existing := collectBlockIDs(doc.Blocks)
		for id := range collectBlockIDs([]Block{*op.Block}) {
			if existing[id] {
				return *doc, op, fmt.Errorf("%w: duplicate block id %q", ErrInvalidOp, id)
			}
		}
		if err := validateBlockSubtree(*op.Block); err != nil {
			return *doc, op, err
		}
		parentType, listPtr, err := targetChildrenPtr(doc, op.ParentID)
		if err != nil {
			return *doc, op, err
		}
		if err := validateChildPlacement(parentType, op.Block.T); err != nil {
			return *doc, op, err
		}
		idx := clampIndex(op.Index, len(*listPtr))
		cp := CloneBlock(*op.Block)
		*listPtr = slices.Insert(*listPtr, idx, cp)
		inserted := CloneBlock(cp)
		rec := op
		rec.Index = idx
		rec.Block = &inserted
		return *doc, rec, nil

	case OpDelete:
		if op.BlockID == "" {
			return *doc, op, fmt.Errorf("%w: delete requires block_id", ErrInvalidOp)
		}
		parentID, _, _, idx, found := findBlockSlot(&doc.Blocks, "", "", op.BlockID)
		if !found {
			return *doc, op, fmt.Errorf("%w: block %q not found", ErrInvalidOp, op.BlockID)
		}
		removed, _, ok := removeBlock(&doc.Blocks, "", op.BlockID)
		if !ok {
			return *doc, op, fmt.Errorf("%w: block %q not found", ErrInvalidOp, op.BlockID)
		}
		rec := op
		rec.ParentID = parentID
		rec.Index = idx
		rec.DeletedIDs = collectOrderedBlockIDs([]Block{removed})
		return *doc, rec, nil

	case OpMove:
		if op.BlockID == "" {
			return *doc, op, fmt.Errorf("%w: move requires block_id", ErrInvalidOp)
		}
		blkPtr := findBlockPtr(doc.Blocks, op.BlockID)
		if blkPtr == nil {
			return *doc, op, fmt.Errorf("%w: block %q not found", ErrInvalidOp, op.BlockID)
		}
		if op.ParentID != "" && (op.ParentID == op.BlockID || findBlockPtr(blkPtr.Kids, op.ParentID) != nil) {
			return *doc, op, fmt.Errorf("%w: cannot move %q into %q", ErrMoveCycle, op.BlockID, op.ParentID)
		}
		parentType, _, err := targetChildrenPtr(doc, op.ParentID)
		if err != nil {
			return *doc, op, err
		}
		if err := validateChildPlacement(parentType, blkPtr.T); err != nil {
			return *doc, op, err
		}
		fromParentID, _, _, fromIdx, ok := findBlockSlot(&doc.Blocks, "", "", op.BlockID)
		if !ok {
			return *doc, op, fmt.Errorf("%w: block %q not found", ErrInvalidOp, op.BlockID)
		}
		moved, _, ok := removeBlock(&doc.Blocks, "", op.BlockID)
		if !ok {
			return *doc, op, fmt.Errorf("%w: block %q not found", ErrInvalidOp, op.BlockID)
		}
		_, listPtr, err := targetChildrenPtr(doc, op.ParentID)
		if err != nil {
			return *doc, op, err
		}
		idx := clampIndex(op.Index, len(*listPtr))
		*listPtr = slices.Insert(*listPtr, idx, moved)
		rec := op
		rec.Index = idx
		rec.FromParentID = fromParentID
		fi := fromIdx
		rec.FromIndex = &fi
		return *doc, rec, nil

	case OpSetAttr:
		if op.Key == "" {
			return *doc, op, fmt.Errorf("%w: set_attr requires key", ErrInvalidOp)
		}
		if op.BlockID == "" && op.Key == "page.width" {
			if len(bytes.TrimSpace(op.Value)) == 0 || isJSONNull(op.Value) {
				if doc.Page != nil {
					doc.Page.Width = ""
					if len(doc.Page.Extra) == 0 {
						doc.Page = nil
					}
				}
				rec := op
				rec.Value = nil
				return *doc, rec, nil
			}
			var width string
			if err := json.Unmarshal(op.Value, &width); err != nil {
				return *doc, op, fmt.Errorf("%w: page.width must be a JSON string", ErrInvalidOp)
			}
			if doc.Page == nil {
				doc.Page = &Page{}
			}
			doc.Page.Width = width
			return *doc, op, nil
		}
		if op.BlockID == "" {
			return *doc, op, fmt.Errorf("%w: set_attr requires block_id and key", ErrInvalidOp)
		}
		blkPtr := findBlockPtr(doc.Blocks, op.BlockID)
		if blkPtr == nil {
			return *doc, op, fmt.Errorf("%w: block %q not found", ErrInvalidOp, op.BlockID)
		}
		if len(bytes.TrimSpace(op.Value)) == 0 || isJSONNull(op.Value) {
			delete(blkPtr.Attrs, op.Key)
			if len(blkPtr.Attrs) == 0 {
				blkPtr.Attrs = nil
			}
			rec := op
			rec.Value = nil
			return *doc, rec, nil
		}
		if !json.Valid(op.Value) {
			return *doc, op, fmt.Errorf("%w: set_attr value is not valid JSON", ErrInvalidOp)
		}
		if blkPtr.Attrs == nil {
			blkPtr.Attrs = map[string]json.RawMessage{}
		}
		blkPtr.Attrs[op.Key] = cloneRaw(op.Value)
		return *doc, op, nil

	case OpReplace:
		if op.Block == nil || op.Block.T == "" {
			return *doc, op, fmt.Errorf("%w: replace requires block with type", ErrInvalidOp)
		}
		targetID := op.BlockID
		if targetID == "" {
			targetID = op.Block.ID
		}
		if targetID == "" {
			return *doc, op, fmt.Errorf("%w: replace requires block_id", ErrInvalidOp)
		}
		parentType, blkPtr, ok := findBlockWithParentType(doc.Blocks, "", targetID)
		if !ok {
			return *doc, op, fmt.Errorf("%w: block %q not found", ErrInvalidOp, targetID)
		}
		if err := validateChildPlacement(parentType, op.Block.T); err != nil {
			return *doc, op, err
		}
		cp := CloneBlock(*op.Block)
		cp.ID = targetID
		if err := validateBlockSubtree(cp); err != nil {
			return *doc, op, err
		}
		oldSubtreeIDs := collectOrderedBlockIDs([]Block{*blkPtr})
		newIDs := map[string]bool{}
		for _, id := range collectOrderedBlockIDs([]Block{cp}) {
			if newIDs[id] {
				return *doc, op, fmt.Errorf("%w: duplicate block id %q", ErrInvalidOp, id)
			}
			newIDs[id] = true
		}
		otherIDs := collectBlockIDs(doc.Blocks)
		for _, id := range oldSubtreeIDs {
			delete(otherIDs, id)
		}
		for id := range newIDs {
			if otherIDs[id] {
				return *doc, op, fmt.Errorf("%w: duplicate block id %q", ErrInvalidOp, id)
			}
		}
		var removedDescendants []string
		for _, id := range oldSubtreeIDs {
			if id != targetID && !newIDs[id] {
				removedDescendants = append(removedDescendants, id)
			}
		}
		oldText := RunsPlainText(blkPtr.C)
		oldTexts := rewrittenKidTexts(blkPtr.Kids, cp.Kids)
		replacement := CloneBlock(cp)
		*blkPtr = cp
		rec := op
		rec.BlockID = targetID
		rec.Block = &replacement
		rec.DeletedIDs = removedDescendants
		rec.OldText = &oldText
		rec.OldTexts = oldTexts
		return *doc, rec, nil

	case OpSplice:
		if op.BlockID == "" {
			return *doc, op, fmt.Errorf("%w: splice requires block_id", ErrInvalidOp)
		}
		blkPtr := findBlockPtr(doc.Blocks, op.BlockID)
		if blkPtr == nil {
			return *doc, op, fmt.Errorf("%w: block %q not found", ErrInvalidOp, op.BlockID)
		}
		nextRuns, err := applySpliceToRuns(blkPtr.C, op.At, op.Del, op.Ins)
		if err != nil {
			return *doc, op, err
		}
		blkPtr.C = nextRuns
		return *doc, op, nil

	case OpFormat:
		if op.BlockID == "" || op.Mark == nil || op.Mark.Tag == "" {
			return *doc, op, fmt.Errorf("%w: format requires block_id and mark", ErrInvalidOp)
		}
		if op.Mode != FormatAdd && op.Mode != FormatRemove {
			return *doc, op, fmt.Errorf("%w: format mode must be add or remove", ErrInvalidOp)
		}
		blkPtr := findBlockPtr(doc.Blocks, op.BlockID)
		if blkPtr == nil {
			return *doc, op, fmt.Errorf("%w: block %q not found", ErrInvalidOp, op.BlockID)
		}
		nextRuns, err := applyFormatToRuns(blkPtr.C, op.Start, op.End, *op.Mark, op.Mode)
		if err != nil {
			return *doc, op, err
		}
		blkPtr.C = nextRuns
		return *doc, op, nil

	case OpSplit:
		if op.BlockID == "" || op.NewID == "" {
			return *doc, op, fmt.Errorf("%w: split requires block_id and new_id", ErrInvalidOp)
		}
		if findBlockPtr(doc.Blocks, op.NewID) != nil {
			return *doc, op, fmt.Errorf("%w: duplicate block id %q", ErrInvalidOp, op.NewID)
		}
		parentID, parentType, listPtr, idx, ok := findBlockSlot(&doc.Blocks, "", "", op.BlockID)
		if !ok {
			return *doc, op, fmt.Errorf("%w: block %q not found", ErrInvalidOp, op.BlockID)
		}
		blk := &(*listPtr)[idx]
		left, right, err := splitRunsAt(blk.C, op.At)
		if err != nil {
			return *doc, op, err
		}
		newType := op.NewType
		if newType == "" {
			switch blk.T {
			case BlockListItem, BlockTodo:
				newType = blk.T
			default:
				newType = BlockParagraph
			}
		}
		if err := validateChildPlacement(parentType, newType); err != nil {
			return *doc, op, err
		}
		blk.C = left
		next := Block{ID: op.NewID, T: newType, C: right}
		if newType == BlockTodo {
			next.Attrs = map[string]json.RawMessage{"checked": mustRawJSON(false)}
		}
		*listPtr = slices.Insert(*listPtr, idx+1, next)
		rec := op
		rec.ParentID = parentID
		rec.Index = idx + 1
		rec.NewType = newType
		return *doc, rec, nil

	case OpJoin:
		if op.TargetID == "" || op.SourceID == "" || op.TargetID == op.SourceID {
			return *doc, op, fmt.Errorf("%w: join requires distinct target_id and source_id", ErrInvalidOp)
		}
		targetPtr := findBlockPtr(doc.Blocks, op.TargetID)
		sourcePtr := findBlockPtr(doc.Blocks, op.SourceID)
		if targetPtr == nil || sourcePtr == nil {
			return *doc, op, fmt.Errorf("%w: join block not found", ErrInvalidOp)
		}
		if findBlockPtr(targetPtr.Kids, op.SourceID) != nil || findBlockPtr(sourcePtr.Kids, op.TargetID) != nil {
			return *doc, op, fmt.Errorf("%w: cannot join ancestor and descendant", ErrInvalidOp)
		}
		for _, kid := range sourcePtr.Kids {
			if err := validateChildPlacement(targetPtr.T, kid.T); err != nil {
				return *doc, op, err
			}
		}
		sourceParentID, _, _, sourceIndex, _ := findBlockSlot(&doc.Blocks, "", "", op.SourceID)
		targetLen := len(RunsPlainText(targetPtr.C))
		targetMarkTags := distinctMarkTags(targetPtr.C)
		targetKidsLen := len(targetPtr.Kids)
		removed, _, ok := removeBlock(&doc.Blocks, "", op.SourceID)
		if !ok {
			return *doc, op, fmt.Errorf("%w: source block %q not found", ErrInvalidOp, op.SourceID)
		}
		srcCopy := CloneBlock(removed)
		targetPtr = findBlockPtr(doc.Blocks, op.TargetID)
		combined := make([]Run, 0, len(targetPtr.C)+len(removed.C))
		combined = append(combined, targetPtr.C...)
		combined = append(combined, removed.C...)
		targetPtr.C = coalesceRuns(combined)
		if len(removed.Kids) > 0 {
			targetPtr.Kids = append(targetPtr.Kids, removed.Kids...)
		}
		rec := op
		rec.ParentID = sourceParentID
		rec.Index = sourceIndex
		rec.TargetType = targetPtr.T
		rec.TargetLen = targetLen
		rec.TargetMarkTags = targetMarkTags
		rec.TargetKidsLen = targetKidsLen
		rec.Source = &srcCopy
		return *doc, rec, nil

	default:
		return *doc, op, fmt.Errorf("%w: unknown op %q", ErrInvalidOp, op.Op)
	}
}

func TransformOps(clientOps, serverOps []Op, clientFirst bool) []Op {
	a := expandAtomicOps(clientOps)
	b := expandAtomicOps(serverOps)
	aAfter, _ := transformOpSeq(a, b, clientFirst)
	return aAfter
}

func expandAtomicOps(ops []Op) []Op {
	out := make([]Op, 0, len(ops))
	for _, op := range ops {
		if op.Op == OpSplice && op.Del > 0 && op.Ins != "" {
			out = append(out,
				Op{Op: OpSplice, BlockID: op.BlockID, At: op.At, Del: op.Del},
				Op{Op: OpSplice, BlockID: op.BlockID, At: op.At, Ins: op.Ins},
			)
			continue
		}
		out = append(out, op)
	}
	return out
}

func transformOpSeq(a, b []Op, aFirst bool) ([]Op, []Op) {
	bOut := make([]Op, 0, len(b))
	for _, bs := range b {
		pieces := []Op{bs}
		nextA := make([]Op, 0, len(a))
		for _, as := range a {
			var afterA []Op
			afterA, pieces = transformOpOverPieces(as, pieces, aFirst)
			nextA = append(nextA, afterA...)
		}
		a = nextA
		bOut = append(bOut, pieces...)
	}
	return a, bOut
}

func transformOpOverPieces(c Op, pieces []Op, aFirst bool) ([]Op, []Op) {
	cAfter := []Op{c}
	var piecesAfter []Op
	for _, p := range pieces {
		ps := []Op{p}
		nextC := make([]Op, 0, len(cAfter))
		for _, x := range cAfter {
			var afterX []Op
			if len(ps) == 1 {
				afterX, ps = transformOpPair(x, ps[0], aFirst)
			} else {
				afterX, ps = transformOpSeq([]Op{x}, ps, aFirst)
			}
			nextC = append(nextC, afterX...)
		}
		cAfter = nextC
		piecesAfter = append(piecesAfter, ps...)
	}
	return cAfter, piecesAfter
}

func transformOpPair(a, b Op, aFirst bool) ([]Op, []Op) {
	if a.Op == OpDelete && b.Op == OpDelete {
		if a.BlockID == b.BlockID || slices.Contains(b.DeletedIDs, a.BlockID) {
			return nil, nil
		}
		if slices.Contains(a.DeletedIDs, b.BlockID) {
			return nil, nil
		}
	}
	if b.Op == OpDelete && a.Op == OpMove && !idInDeleted(a.BlockID, b.BlockID, b.DeletedIDs) && idInDeleted(a.ParentID, b.BlockID, b.DeletedIDs) {
		aAfter, evacuate := evacuateMove(a, b.ParentID, b.Index)
		return aAfter, []Op{evacuate, b}
	}
	if a.Op == OpDelete && b.Op == OpMove && !idInDeleted(b.BlockID, a.BlockID, a.DeletedIDs) && idInDeleted(b.ParentID, a.BlockID, a.DeletedIDs) {
		bAfter, evacuate := evacuateMove(b, a.ParentID, a.Index)
		return []Op{evacuate, a}, bAfter
	}
	if a.Op == OpMove && b.Op == OpReplace && movesIntoReplace(a, b) {
		return transformMoveIntoReplace(a, b)
	}
	if a.Op == OpReplace && b.Op == OpMove && movesIntoReplace(b, a) {
		bAfter, aAfter := transformMoveIntoReplace(b, a)
		return aAfter, bAfter
	}
	if a.Op == OpJoin && removesOneSideOfJoin(b, a) {
		return nil, removalAfterJoin(b, a)
	}
	if b.Op == OpJoin && removesOneSideOfJoin(a, b) {
		return removalAfterJoin(a, b), nil
	}
	if b.Op == OpDelete && opTargetsAnyBlock(a, b.BlockID, b.DeletedIDs) {
		return nil, []Op{deleteAfterDropping(b, a)}
	}
	if a.Op == OpDelete && opTargetsAnyBlock(b, a.BlockID, a.DeletedIDs) {
		return []Op{deleteAfterDropping(a, b)}, nil
	}

	if a.Op == OpReplace && b.Op == OpReplace && a.BlockID == b.BlockID {
		if aFirst {
			return []Op{a}, nil
		}
		return nil, []Op{b}
	}
	if b.Op == OpReplace && opTargetsRemovedByReplace(a, b) {
		return nil, []Op{b}
	}
	if a.Op == OpReplace && opTargetsRemovedByReplace(b, a) {
		return []Op{a}, nil
	}
	if b.Op == OpReplace && a.BlockID == b.BlockID && isInlineBlockOp(a.Op) {
		return transformInlineVsReplace(a, b, aFirst)
	}
	if a.Op == OpReplace && b.BlockID == a.BlockID && isInlineBlockOp(b.Op) {
		bAfter, aAfter := transformInlineVsReplace(b, a, !aFirst)
		return aAfter, bAfter
	}
	if b.Op == OpReplace {
		if aAfter, bAfter, inside := transformOpInsideReplace(a, b, aFirst); inside {
			return aAfter, bAfter
		}
	}
	if a.Op == OpReplace {
		if bAfter, aAfter, inside := transformOpInsideReplace(b, a, !aFirst); inside {
			return aAfter, bAfter
		}
	}

	if a.Op == OpSplice && b.Op == OpSplice {
		if a.BlockID != b.BlockID {
			return []Op{a}, []Op{b}
		}
		aParts, bParts := transformSplicePair(
			textSplice{At: a.At, Del: a.Del, Ins: a.Ins},
			textSplice{At: b.At, Del: b.Del, Ins: b.Ins},
			aFirst,
		)
		return splicesToOps(a.BlockID, aParts), splicesToOps(b.BlockID, bParts)
	}

	if a.Op == OpSplice && b.Op == OpSplit {
		return transformSpliceVsSplit(a, b, aFirst)
	}
	if a.Op == OpSplit && b.Op == OpSplice {
		bAfter, aAfter := transformSpliceVsSplit(b, a, !aFirst)
		return aAfter, bAfter
	}

	if a.Op == OpFormat && b.Op == OpSplice {
		return transformFormatVsSplice(a, b), []Op{b}
	}
	if a.Op == OpSplice && b.Op == OpFormat {
		return []Op{a}, transformFormatVsSplice(b, a)
	}

	if a.Op == OpFormat && b.Op == OpSplit {
		return transformFormatVsSplit(a, b), []Op{b}
	}
	if a.Op == OpSplit && b.Op == OpFormat {
		return []Op{a}, transformFormatVsSplit(b, a)
	}

	if a.Op == OpSplit && b.Op == OpSplit {
		if a.BlockID == b.BlockID {
			if a.At == b.At {
				return nil, nil
			}
			if a.At < b.At {
				b.BlockID = a.NewID
				b.At -= a.At
				return []Op{a}, []Op{b}
			}
			a.BlockID = b.NewID
			a.At -= b.At
			return []Op{a}, []Op{b}
		}
		return []Op{a}, []Op{b}
	}

	if b.Op == OpJoin {
		return transformOpVsJoin(a, b)
	}
	if a.Op == OpJoin {
		bAfter, aAfter := transformOpVsJoin(b, a)
		return aAfter, bAfter
	}

	if a.Op == OpInsert && b.Op == OpInsert {
		if a.ParentID == b.ParentID {
			if a.Index < b.Index || (a.Index == b.Index && aFirst) {
				b.Index++
			} else {
				a.Index++
			}
		}
		return []Op{a}, []Op{b}
	}

	if a.Op == OpSetAttr && b.Op == OpSetAttr && a.BlockID == b.BlockID && a.Key == b.Key {
		if aFirst {
			return []Op{a}, nil
		}
		return nil, []Op{b}
	}
	if a.Op == OpMove && b.Op == OpMove && a.BlockID == b.BlockID {
		if aFirst {
			return []Op{moveFrom(a, b)}, nil
		}
		return nil, []Op{moveFrom(b, a)}
	}

	if a.Op == OpMove && b.Op == OpSplit && a.BlockID == b.BlockID {
		return moveBothHalves(a, b), []Op{splitAfterMove(b, a)}
	}
	if a.Op == OpSplit && b.Op == OpMove && a.BlockID == b.BlockID {
		return []Op{splitAfterMove(a, b)}, moveBothHalves(b, a)
	}

	origA := a
	a = adjustSiblingIndex(origA, b, aFirst)
	b = adjustSiblingIndex(b, origA, !aFirst)
	return []Op{a}, []Op{b}
}

func moveFrom(mv, earlier Op) Op {
	mv.FromParentID, mv.FromIndex = earlier.ParentID, &earlier.Index
	return mv
}

func evacuateMove(mv Op, parentID string, index int) ([]Op, Op) {
	if mv.FromIndex != nil {
		return nil, Op{Op: OpMove, BlockID: mv.BlockID, ParentID: mv.FromParentID, Index: *mv.FromIndex}
	}
	evacuate := Op{Op: OpMove, BlockID: mv.BlockID, ParentID: parentID, Index: index}
	return []Op{evacuate}, evacuate
}

func idInDeleted(id, rootID string, deleted []string) bool {
	if id == "" {
		return false
	}
	if id == rootID {
		return true
	}
	return slices.Contains(deleted, id)
}

func isInlineBlockOp(k OpKind) bool {
	return k == OpSplice || k == OpFormat || k == OpSplit
}

func supportsInlineTextBlockType(t string) bool {
	switch t {
	case BlockParagraph, BlockHeading1, BlockHeading2, BlockHeading3,
		BlockListItem, BlockTodo, BlockToggle, BlockQuote, BlockCallout, BlockCode, BlockMermaid,
		BlockTableCell, BlockRawMD:
		return true
	default:
		return false
	}
}

func diffReplaceTextSplices(blockID, oldText, newText string) []Op {
	if oldText == newText {
		return nil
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
	return expandAtomicOps([]Op{{
		Op:      OpSplice,
		BlockID: blockID,
		At:      start,
		Del:     oldEnd - start,
		Ins:     newText[start:newEnd],
	}})
}

func dropInlineAgainstReplace(inlineOp, repl Op) ([]Op, []Op) {
	if inlineOp.Op == OpSplit && inlineOp.NewID != "" && !slices.Contains(repl.DeletedIDs, inlineOp.NewID) {
		nextRepl := repl
		nextRepl.DeletedIDs = append(slices.Clone(repl.DeletedIDs), inlineOp.NewID)
		return nil, []Op{nextRepl}
	}
	return nil, []Op{repl}
}

func rewrittenKidTexts(before, after []Block) map[string]string {
	old := blockTexts(before)
	var out map[string]string
	for id, text := range blockTexts(after) {
		if was, kept := old[id]; kept && was != text {
			if out == nil {
				out = map[string]string{}
			}
			out[id] = was
		}
	}
	return out
}

func blockTexts(blocks []Block) map[string]string {
	texts := map[string]string{}
	var walk func([]Block)
	walk = func(list []Block) {
		for _, b := range list {
			texts[b.ID] = RunsPlainText(b.C)
			walk(b.Kids)
		}
	}
	walk(blocks)
	return texts
}

func oldKidText(repl Op, kid Block) string {
	if old, rewritten := repl.OldTexts[kid.ID]; rewritten {
		return old
	}
	return RunsPlainText(kid.C)
}

func withOldKidText(repl Op, id, old string) Op {
	repl.OldTexts = maps.Clone(repl.OldTexts)
	if repl.OldTexts == nil {
		repl.OldTexts = map[string]string{}
	}
	repl.OldTexts[id] = old
	return repl
}

func transformOpInsideReplace(c, repl Op, cFirst bool) ([]Op, []Op, bool) {
	if repl.Block == nil {
		return nil, nil, false
	}
	keeps := func(id string) bool { return id != "" && findBlockPtr(repl.Block.Kids, id) != nil }
	holds := func(parentID string) bool { return parentID == repl.BlockID || keeps(parentID) }
	switch c.Op {
	case OpSplice, OpFormat, OpSplit:
		if !keeps(c.BlockID) {
			return nil, nil, false
		}
		cAfter, replAfter := transformInlineInsideReplace(c, repl, cFirst)
		return cAfter, []Op{replAfter}, true
	case OpSetAttr, OpDelete, OpReplace:
		if !keeps(c.BlockID) {
			return nil, nil, false
		}
	case OpInsert:
		if !holds(c.ParentID) {
			return nil, nil, false
		}
	case OpMove:
		if !keeps(c.BlockID) {
			return nil, nil, false
		}
		if !holds(c.ParentID) {
			cAfter, replAfter := transformMoveOutOfReplace(c, repl)
			return cAfter, replAfter, true
		}
	case OpJoin:
		if !keeps(c.TargetID) || c.Source == nil || c.SourceID == repl.BlockID {
			return nil, nil, false
		}
	}
	root := CloneBlock(*repl.Block)
	root.ID = repl.BlockID
	blocks := []Block{root}
	if c.Op == OpJoin && !keeps(c.SourceID) {
		blocks = append(blocks, *c.Source)
	}
	after, committed, err := ApplyOps(Doc{V: SchemaVersion, Blocks: blocks}, []Op{c})
	if err != nil {
		return nil, nil, false
	}
	next := repl
	next.Block = &after.Blocks[0]
	if c.Op == OpDelete || c.Op == OpReplace {
		gone := slices.DeleteFunc(slices.Clone(c.DeletedIDs), func(id string) bool { return findBlockPtr(after.Blocks, id) != nil })
		committed[0].DeletedIDs = unionDistinctStrings(committed[0].DeletedIDs, gone)
	}
	switch c.Op {
	case OpJoin:
		if !keeps(c.SourceID) {
			committed[0].ParentID, committed[0].Index = c.ParentID, c.Index
		}
		target, source := findBlockPtr(blocks, c.TargetID), findBlockPtr(blocks, c.SourceID)
		next = withOldKidText(next, c.TargetID, oldKidText(repl, *target)+oldKidText(repl, *source))
	case OpReplace:
		for id, text := range blockTexts([]Block{*committed[0].Block}) {
			next = withOldKidText(next, id, text)
		}
	}
	return committed, []Op{next}, true
}

func transformMoveOutOfReplace(mv, repl Op) ([]Op, []Op) {
	root := CloneBlock(*repl.Block)
	parentID, _, _, index, _ := findBlockSlot(&root.Kids, repl.BlockID, root.T, mv.BlockID)
	moved, _, _ := removeBlock(&root.Kids, "", mv.BlockID)
	mv.FromParentID, mv.FromIndex = parentID, &index
	old := oldKidText(repl, moved)
	rest, kid := repl, repl
	rest.Block = &root
	kid.BlockID, kid.Block, kid.OldText = moved.ID, &moved, &old
	return []Op{mv}, []Op{rest, kid}
}

func movesIntoReplace(mv, repl Op) bool {
	inside := func(id string) bool {
		return idInDeleted(id, repl.BlockID, repl.DeletedIDs) || (repl.Block != nil && id != "" && findBlockPtr(repl.Block.Kids, id) != nil)
	}
	return repl.Block != nil && inside(mv.ParentID) && !inside(mv.BlockID)
}

func transformMoveIntoReplace(mv, repl Op) ([]Op, []Op) {
	root := *repl.Block
	root.ID = repl.BlockID
	parent := findBlockPtr([]Block{root}, mv.ParentID)
	if parent == nil || validateChildPlacement(parent.T, BlockParagraph) != nil {
		mvAfter, moveBack := evacuateMove(mv, "", documentEnd)
		return mvAfter, []Op{moveBack, repl}
	}
	stepAside := Op{Op: OpMove, BlockID: mv.BlockID, Index: documentEnd}
	putBack := Op{Op: OpMove, BlockID: mv.BlockID, ParentID: mv.ParentID, Index: mv.Index}
	return []Op{mv}, []Op{stepAside, repl, putBack}
}

func splitAfterMove(split, mv Op) Op {
	split.ParentID, split.Index = mv.ParentID, mv.Index+1
	return split
}

func moveBothHalves(mv, split Op) []Op {
	right := Op{Op: OpMove, BlockID: split.NewID, ParentID: mv.ParentID, Index: mv.Index + 1, FromParentID: split.ParentID, FromIndex: &split.Index}
	return []Op{adjustSiblingIndex(mv, split, false), right}
}

func transformInlineInsideReplace(c, repl Op, cFirst bool) ([]Op, Op) {
	root := CloneBlock(*repl.Block)
	next := repl
	next.Block = &root
	parentID, _, siblings, index, _ := findBlockSlot(&root.Kids, repl.BlockID, root.T, c.BlockID)
	kid := (*siblings)[index]
	old := oldKidText(repl, kid)
	cAfter, kidAfter := transformInlineVsReplace(c, Op{
		Op:         OpReplace,
		BlockID:    kid.ID,
		ParentID:   parentID,
		Block:      &kid,
		DeletedIDs: repl.DeletedIDs,
		OldText:    &old,
	}, cFirst)
	for _, r := range kidAfter {
		if r.BlockID == kid.ID {
			(*siblings)[index] = *r.Block
			next.DeletedIDs = r.DeletedIDs
		} else {
			*siblings = slices.Insert(*siblings, index+1, *r.Block)
		}
		next = withOldKidText(next, r.BlockID, *r.OldText)
	}
	return cAfter, next
}

func transformInlineVsReplace(inlineOp, repl Op, inlineFirst bool) ([]Op, []Op) {
	if repl.OldText == nil || repl.Block == nil {
		return dropInlineAgainstReplace(inlineOp, repl)
	}
	oldText := *repl.OldText
	switch inlineOp.Op {
	case OpSplice:
		if inlineOp.At < 0 || inlineOp.Del < 0 || inlineOp.At+inlineOp.Del > len(oldText) ||
			!utf8.ValidString(oldText[:inlineOp.At]) || !utf8.ValidString(oldText[:inlineOp.At+inlineOp.Del]) {
			return nil, []Op{repl}
		}
	case OpFormat:
		if inlineOp.Start < 0 || inlineOp.End < inlineOp.Start || inlineOp.End > len(oldText) ||
			!utf8.ValidString(oldText[:inlineOp.Start]) || !utf8.ValidString(oldText[:inlineOp.End]) {
			return nil, []Op{repl}
		}
	case OpSplit:
		if inlineOp.At < 0 || inlineOp.At > len(oldText) || !utf8.ValidString(oldText[:inlineOp.At]) {
			return dropInlineAgainstReplace(inlineOp, repl)
		}
	default:
		return nil, []Op{repl}
	}

	newText := RunsPlainText(repl.Block.C)
	diffOps := diffReplaceTextSplices(repl.BlockID, oldText, newText)
	rebasedInline, _ := transformOpSeq([]Op{inlineOp}, diffOps, inlineFirst)
	if !supportsInlineTextBlockType(repl.Block.T) {
		rebasedInline = nil
		if inlineOp.Op == OpSplit {
			end := inlineOp
			end.At = len(newText)
			rebasedInline = []Op{end}
		}
	}

	switch inlineOp.Op {
	case OpSplice:
		nextBlock := CloneBlock(*repl.Block)
		for _, sp := range rebasedInline {
			nextRuns, err := applySpliceToRuns(nextBlock.C, sp.At, sp.Del, sp.Ins)
			if err != nil {
				return nil, []Op{repl}
			}
			nextBlock.C = nextRuns
		}
		nextOld := oldText[:inlineOp.At] + inlineOp.Ins + oldText[inlineOp.At+inlineOp.Del:]
		nextRepl := repl
		nextRepl.Block = &nextBlock
		nextRepl.OldText = &nextOld
		return rebasedInline, []Op{nextRepl}

	case OpFormat:
		nextBlock := CloneBlock(*repl.Block)
		for _, fm := range rebasedInline {
			if fm.Mark == nil {
				continue
			}
			nextRuns, err := applyFormatToRuns(nextBlock.C, fm.Start, fm.End, *fm.Mark, fm.Mode)
			if err != nil {
				return nil, []Op{repl}
			}
			nextBlock.C = nextRuns
		}
		nextOld := oldText
		nextRepl := repl
		nextRepl.Block = &nextBlock
		nextRepl.OldText = &nextOld
		return rebasedInline, []Op{nextRepl}

	case OpSplit:
		if len(rebasedInline) != 1 || rebasedInline[0].Op != OpSplit {
			return dropInlineAgainstReplace(inlineOp, repl)
		}
		sp := rebasedInline[0]
		leftRuns, rightRuns, err := splitRunsAt(repl.Block.C, sp.At)
		if err != nil {
			return dropInlineAgainstReplace(inlineOp, repl)
		}
		leftBlock := CloneBlock(*repl.Block)
		leftBlock.C = leftRuns
		resolvedType := sp.NewType
		if resolvedType == "" {
			if leftBlock.T == BlockListItem || leftBlock.T == BlockTodo {
				resolvedType = leftBlock.T
			} else {
				resolvedType = BlockParagraph
			}
		}
		rightBlock := Block{ID: sp.NewID, T: resolvedType, C: rightRuns}
		if resolvedType == BlockTodo {
			rightBlock.Attrs = map[string]json.RawMessage{"checked": json.RawMessage("false")}
		}
		oldLeft := oldText[:inlineOp.At]
		oldRight := oldText[inlineOp.At:]
		leftRepl := repl
		leftRepl.Block = &leftBlock
		leftRepl.OldText = &oldLeft
		rightRepl := Op{
			Op:      OpReplace,
			BlockID: sp.NewID,
			Block:   &rightBlock,
			OldText: &oldRight,
		}
		return rebasedInline, []Op{rightRepl, leftRepl}
	}
	return nil, []Op{repl}
}

func opTargetsAnyBlock(op Op, rootID string, deleted []string) bool {
	if opTargetsBlock(op, rootID) {
		return true
	}
	for _, id := range deleted {
		if opTargetsBlock(op, id) {
			return true
		}
	}
	return false
}

func opTargetsRemovedByReplace(op, repl Op) bool {
	for _, id := range repl.DeletedIDs {
		if opTargetsBlock(op, id) {
			return true
		}
	}
	return false
}

func opTargetsBlock(op Op, blockID string) bool {
	if blockID == "" {
		return false
	}
	return op.BlockID == blockID || op.ParentID == blockID || op.TargetID == blockID || op.SourceID == blockID
}

func splicesToOps(blockID string, parts []textSplice) []Op {
	out := make([]Op, 0, len(parts))
	for _, p := range parts {
		if p.Del == 0 && p.Ins == "" {
			continue
		}
		out = append(out, Op{Op: OpSplice, BlockID: blockID, At: p.At, Del: p.Del, Ins: p.Ins})
	}
	return out
}

func transformSpliceVsSplit(sp, split Op, spliceFirst bool) ([]Op, []Op) {
	if sp.BlockID != split.BlockID {
		return []Op{sp}, []Op{split}
	}
	if sp.Del == 0 {
		if sp.At < split.At || (sp.At == split.At && spliceFirst) {
			split.At += len(sp.Ins)
			return []Op{sp}, []Op{split}
		}
		sp.BlockID = split.NewID
		sp.At -= split.At
		return []Op{sp}, []Op{split}
	}
	if sp.At+sp.Del <= split.At {
		split.At -= sp.Del
		return []Op{sp}, []Op{split}
	}
	if sp.At >= split.At {
		sp.BlockID = split.NewID
		sp.At -= split.At
		return []Op{sp}, []Op{split}
	}
	leftDel := split.At - sp.At
	rightDel := sp.At + sp.Del - split.At
	split.At = sp.At
	var spAfter []Op
	if leftDel > 0 {
		spAfter = append(spAfter, Op{Op: OpSplice, BlockID: sp.BlockID, At: sp.At, Del: leftDel})
	}
	if rightDel > 0 {
		spAfter = append(spAfter, Op{Op: OpSplice, BlockID: split.NewID, At: 0, Del: rightDel})
	}
	return spAfter, []Op{split}
}

func transformFormatVsSplice(f, s Op) []Op {
	if f.BlockID != s.BlockID {
		return []Op{f}
	}
	start := transformOffsetThroughSplice(f.Start, s.At, s.Del, s.Ins, false)
	end := transformOffsetThroughSplice(f.End, s.At, s.Del, s.Ins, false)
	if end <= start {
		return nil
	}
	f.Start, f.End = start, end
	return []Op{f}
}

func transformFormatVsSplit(f, split Op) []Op {
	if f.BlockID != split.BlockID || f.End <= split.At {
		return []Op{f}
	}
	if f.Start >= split.At {
		f.BlockID = split.NewID
		f.Start -= split.At
		f.End -= split.At
		return []Op{f}
	}
	left := f
	left.End = split.At
	right := f
	right.BlockID = split.NewID
	right.Start = 0
	right.End = f.End - split.At
	return []Op{left, right}
}

func distinctMarkTags(runs []Run) []string {
	var tags []string
	for _, r := range runs {
		for _, m := range r.Marks {
			if m.Tag != "" && !slices.Contains(tags, m.Tag) {
				tags = append(tags, m.Tag)
			}
		}
	}
	slices.Sort(tags)
	return tags
}

func unionDistinctStrings(a, b []string) []string {
	out := slices.Clone(a)
	for _, s := range b {
		if s != "" && !slices.Contains(out, s) {
			out = append(out, s)
		}
	}
	slices.Sort(out)
	return out
}

func runsEqual(a, b []Run) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i].Text != b[i].Text || !marksEqual(a[i].Marks, b[i].Marks) {
			return false
		}
	}
	return true
}

func blocksSliceEqualCanonical(a, b []Block) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if !blocksEqualCanonical(a[i], b[i]) {
			return false
		}
	}
	return true
}

func transformOpVsJoin(c, j Op) ([]Op, []Op) {
	if j.Source == nil {
		j.Source = &Block{ID: j.SourceID, T: BlockParagraph}
	}
	switch {
	case c.Op == OpJoin:
		return joinAfterJoin(c, j), joinAfterJoin(j, c)
	case c.Op == OpReplace && c.Block != nil && c.BlockID == j.TargetID:
		return transformReplaceVsJoinTarget(c, j)
	case c.Op == OpReplace && c.Block != nil && c.BlockID == j.SourceID:
		return transformReplaceVsJoinSource(c, j)
	case c.Op == OpSplit && c.BlockID == j.TargetID:
		return transformSplitVsJoinTarget(c, j)
	default:
		return transformOpAgainstJoin(c, j), []Op{joinAfterOp(j, c)}
	}
}

func joinHolds(targetType string, source Block) bool {
	if !supportsInlineTextBlockType(targetType) || !supportsInlineTextBlockType(source.T) {
		return false
	}
	return !slices.ContainsFunc(source.Kids, func(kid Block) bool {
		return validateChildPlacement(targetType, kid.T) != nil
	})
}

func mergeJoinSource(target, source Block) Block {
	merged, src := CloneBlock(target), CloneBlock(source)
	merged.C = coalesceRuns(append(merged.C, src.C...))
	merged.Kids = append(merged.Kids, src.Kids...)
	return merged
}

func joinAfterJoin(c, j Op) []Op {
	if c.SourceID == j.SourceID {
		return nil
	}
	if c.TargetID == j.SourceID {
		c.TargetID = j.TargetID
		c.TargetType = j.TargetType
		c.TargetLen += j.TargetLen
		c.TargetKidsLen += j.TargetKidsLen
		c.TargetMarkTags = unionDistinctStrings(c.TargetMarkTags, j.TargetMarkTags)
	}
	switch {
	case c.SourceID == j.TargetID && c.Source != nil && j.Source != nil:
		merged := mergeJoinSource(*c.Source, *j.Source)
		c.Source = &merged
	case c.Source != nil:
		source := sourceAfterOp(*c.Source, j)
		c.Source = &source
	}
	return []Op{insertionAgainstJoin(c, j)}
}

func transformReplaceVsJoinTarget(c, j Op) ([]Op, []Op) {
	if c.OldText != nil {
		oldText := *c.OldText + RunsPlainText(j.Source.C)
		c.OldText = &oldText
	}
	if !joinHolds(c.Block.T, *j.Source) {
		if holdsNothing(*j.Source) {
			return []Op{c}, []Op{{Op: OpDelete, BlockID: j.SourceID, ParentID: j.ParentID, Index: j.Index, DeletedIDs: []string{j.SourceID}}}
		}
		c.DeletedIDs = append(slices.Clone(c.DeletedIDs), collectOrderedBlockIDs(j.Source.Kids)...)
		return []Op{c, insertJoinSource(j, *j.Source)}, nil
	}
	j.TargetType = c.Block.T
	j.TargetLen = len(RunsPlainText(c.Block.C))
	j.TargetMarkTags = distinctMarkTags(c.Block.C)
	j.TargetKidsLen = len(c.Block.Kids)
	merged := mergeJoinSource(*c.Block, *j.Source)
	c.Block = &merged
	return []Op{c}, []Op{j}
}

func transformReplaceVsJoinSource(c, j Op) ([]Op, []Op) {
	source := CloneBlock(*c.Block)
	source.ID = j.SourceID
	if !joinHolds(j.TargetType, source) {
		return append(append(spliceJoinedText(j, ""), deleteJoinedKids(j)...), insertJoinSource(j, source)), nil
	}
	out := rewriteJoinedRuns(j, source.C)
	if !blocksSliceEqualCanonical(j.Source.Kids, source.Kids) {
		out = append(out, deleteJoinedKids(j)...)
		for i, kid := range source.Kids {
			kc := CloneBlock(kid)
			out = append(out, Op{Op: OpInsert, ParentID: j.TargetID, Index: j.TargetKidsLen + i, Block: &kc})
		}
	}
	j.Source = &source
	return out, []Op{j}
}

func holdsNothing(b Block) bool {
	return supportsInlineTextBlockType(b.T) && RunsPlainText(b.C) == "" && len(b.Kids) == 0
}

func removes(op Op, id string) bool {
	switch op.Op {
	case OpDelete:
		return idInDeleted(id, op.BlockID, op.DeletedIDs) || slices.Contains(op.SplitOff, id)
	case OpReplace:
		return slices.Contains(op.DeletedIDs, id)
	default:
		return false
	}
}

func removesOneSideOfJoin(removal, j Op) bool {
	target, source := removes(removal, j.TargetID), removes(removal, j.SourceID)
	return source != target && (source || removal.Op == OpDelete)
}

func deleteAfterDropping(d, dropped Op) Op {
	if dropped.Op == OpSplit {
		d.SplitOff = append(slices.Clone(d.SplitOff), dropped.NewID)
	}
	return d
}

func removalAfterJoin(removal, j Op) []Op {
	if j.Source == nil {
		return []Op{removal}
	}
	if !removes(removal, j.SourceID) {
		return append(separateJoinSource(j), removal)
	}
	out := append(spliceJoinedText(j, ""), deleteJoinedKids(j)...)
	if removal.Op == OpDelete && removal.BlockID == j.SourceID {
		return out
	}
	return append(out, removal)
}

func separateJoinSource(j Op) []Op {
	out := []Op{{Op: OpSplit, BlockID: j.TargetID, At: j.TargetLen, NewID: j.SourceID, NewType: j.Source.T}}
	for i, kid := range j.Source.Kids {
		out = append(out, Op{Op: OpMove, BlockID: kid.ID, ParentID: j.SourceID, Index: i})
	}
	if len(j.Source.Attrs) > 0 || len(j.Source.Extra) > 0 {
		source, text := CloneBlock(*j.Source), RunsPlainText(j.Source.C)
		out = append(out, Op{Op: OpReplace, BlockID: j.SourceID, Block: &source, OldText: &text})
	}
	return append(out, Op{Op: OpMove, BlockID: j.SourceID, ParentID: j.ParentID, Index: j.Index})
}

func spliceJoinedText(j Op, newText string) []Op {
	out := diffReplaceTextSplices(j.TargetID, RunsPlainText(j.Source.C), newText)
	for i := range out {
		out[i].At += j.TargetLen
	}
	return out
}

func insertJoinSource(j Op, source Block) Op {
	block := CloneBlock(source)
	return Op{Op: OpInsert, ParentID: j.ParentID, Index: j.Index, Block: &block}
}

func deleteJoinedKids(j Op) []Op {
	var out []Op
	for _, kid := range j.Source.Kids {
		out = append(out, Op{
			Op:         OpDelete,
			BlockID:    kid.ID,
			ParentID:   j.TargetID,
			Index:      j.TargetKidsLen,
			DeletedIDs: collectOrderedBlockIDs([]Block{kid}),
		})
	}
	return out
}

func rewriteJoinedRuns(j Op, runs []Run) []Op {
	if runsEqual(j.Source.C, runs) {
		return nil
	}
	newText := RunsPlainText(runs)
	out := spliceJoinedText(j, newText)
	if newText == "" {
		return out
	}
	for _, tag := range unionDistinctStrings(distinctMarkTags(j.Source.C), j.TargetMarkTags) {
		out = append(out, Op{
			Op:      OpFormat,
			BlockID: j.TargetID,
			Start:   j.TargetLen,
			End:     j.TargetLen + len(newText),
			Mark:    &Mark{Tag: tag},
			Mode:    FormatRemove,
		})
	}
	at := j.TargetLen
	for _, r := range runs {
		for _, m := range r.Marks {
			out = append(out, Op{
				Op:      OpFormat,
				BlockID: j.TargetID,
				Start:   at,
				End:     at + len(r.Text),
				Mark:    &Mark{Tag: m.Tag, Args: cloneRawSlice(m.Args)},
				Mode:    FormatAdd,
			})
		}
		at += len(r.Text)
	}
	return out
}

func transformSplitVsJoinTarget(c, j Op) ([]Op, []Op) {
	out := []Op{c}
	for i, kid := range j.Source.Kids {
		out = append(out, Op{Op: OpMove, BlockID: kid.ID, ParentID: c.NewID, Index: i})
	}
	j = adjustSiblingIndex(j, c, false)
	j.TargetID = c.NewID
	j.TargetType = c.NewType
	j.TargetLen = max(0, j.TargetLen-c.At)
	j.TargetKidsLen = 0
	return out, []Op{j}
}

func joinAfterOp(j, c Op) Op {
	j = adjustSiblingIndex(j, c, false)
	switch c.Op {
	case OpSplice:
		if c.BlockID == j.TargetID {
			j.TargetLen = max(0, j.TargetLen-c.Del+len(c.Ins))
		}
	case OpFormat:
		if c.BlockID == j.TargetID && c.Mode == FormatAdd && c.Mark != nil {
			j.TargetMarkTags = unionDistinctStrings(j.TargetMarkTags, []string{c.Mark.Tag})
		}
	case OpInsert:
		if c.ParentID == j.TargetID {
			j.TargetKidsLen++
		}
	case OpDelete:
		if c.ParentID == j.TargetID {
			j.TargetKidsLen = max(0, j.TargetKidsLen-1)
		}
	case OpMove:
		if c.FromParentID == j.TargetID {
			j.TargetKidsLen = max(0, j.TargetKidsLen-1)
		}
		if c.ParentID == j.TargetID {
			j.TargetKidsLen++
		}
		if c.BlockID == j.SourceID {
			j.ParentID, j.Index = c.ParentID, c.Index
			return j
		}
	}
	source := sourceAfterOp(*j.Source, c)
	j.Source = &source
	return j
}

func sourceAfterOp(source Block, c Op) Block {
	subtree := []Block{source}
	touches := func(id string) bool { return id != "" && findBlockPtr(subtree, id) != nil }
	if !touches(c.BlockID) && !touches(c.ParentID) && !touches(c.TargetID) {
		return source
	}
	doc := Doc{V: SchemaVersion, Blocks: []Block{CloneBlock(source)}}
	if c.Op == OpMove && !touches(c.ParentID) {
		removeBlock(&doc.Blocks, "", c.BlockID)
	} else if next, _, err := applyOpInPlace(&doc, c); err == nil {
		doc = next
	}
	if after := findBlockPtr(doc.Blocks, source.ID); after != nil {
		return *after
	}
	return source
}

func transformOpAgainstJoin(c, j Op) []Op {
	switch c.Op {
	case OpSplice, OpFormat, OpSplit:
		if c.BlockID != j.SourceID {
			break
		}
		c.BlockID = j.TargetID
		switch c.Op {
		case OpFormat:
			c.Start += j.TargetLen
			c.End += j.TargetLen
		default:
			c.At += j.TargetLen
		}
	case OpDelete, OpSetAttr:
		if c.BlockID == j.SourceID {
			return nil
		}
	case OpMove:
		if c.BlockID == j.SourceID {
			return nil
		}
		c = insertionAgainstJoin(c, j)
	case OpInsert:
		c = insertionAgainstJoin(c, j)
	}
	return []Op{c}
}

func insertionAgainstJoin(c, j Op) Op {
	if c.ParentID == j.SourceID {
		c.ParentID = j.TargetID
		c.Index += j.TargetKidsLen
		return c
	}
	return adjustSiblingIndex(c, j, false)
}

func adjustSiblingIndex(c, s Op, cFirst bool) Op {
	if c.Op != OpInsert && c.Op != OpMove && c.Op != OpJoin {
		return c
	}
	switch s.Op {
	case OpInsert:
		if c.ParentID == s.ParentID && (s.Index < c.Index || (s.Index == c.Index && !cFirst)) {
			c.Index++
		}
	case OpSplit:
		if c.ParentID == s.ParentID && s.Index <= c.Index {
			c.Index++
		}
	case OpDelete, OpJoin:
		if c.ParentID == s.ParentID && s.Index < c.Index {
			c.Index--
		}
	}
	return c
}

type textSplice struct {
	At  int
	Del int
	Ins string
}

func transformSplicePair(a, b textSplice, aFirst bool) ([]textSplice, []textSplice) {
	switch {
	case a.Del > 0 && b.Del > 0:
		return afterSpliceDelete(a, b), afterSpliceDelete(b, a)
	case a.Del > 0:
		return aroundSpliceInsert(a, b), []textSplice{{At: throughSpliceDelete(b.At, a), Ins: b.Ins}}
	case b.Del > 0:
		return []textSplice{{At: throughSpliceDelete(a.At, b), Ins: a.Ins}}, aroundSpliceInsert(b, a)
	case a.At < b.At || (a.At == b.At && aFirst):
		return []textSplice{a}, []textSplice{{At: b.At + len(a.Ins), Ins: b.Ins}}
	default:
		return []textSplice{{At: a.At + len(b.Ins), Ins: a.Ins}}, []textSplice{b}
	}
}

func throughSpliceDelete(at int, d textSplice) int {
	if at <= d.At {
		return at
	}
	if at < d.At+d.Del {
		return d.At
	}
	return at - d.Del
}

func afterSpliceDelete(a, d textSplice) []textSplice {
	start, end := throughSpliceDelete(a.At, d), throughSpliceDelete(a.At+a.Del, d)
	if end == start {
		return nil
	}
	return []textSplice{{At: start, Del: end - start}}
}

func aroundSpliceInsert(d, ins textSplice) []textSplice {
	n := len(ins.Ins)
	if ins.At <= d.At {
		return []textSplice{{At: d.At + n, Del: d.Del}}
	}
	if ins.At >= d.At+d.Del {
		return []textSplice{d}
	}
	return []textSplice{
		{At: d.At, Del: ins.At - d.At},
		{At: d.At + n, Del: d.At + d.Del - ins.At},
	}
}

func transformOffsetThroughSplice(pos, at, del int, ins string, stickRight bool) int {
	if del > 0 {
		pos = throughSpliceDelete(pos, textSplice{At: at, Del: del})
	}
	if ins != "" {
		if at < pos || (at == pos && !stickRight) {
			pos += len(ins)
		}
	}
	return pos
}

func applySpliceToRuns(runs []Run, at, del int, ins string) ([]Run, error) {
	plain := RunsPlainText(runs)
	if at < 0 || del < 0 || at+del > len(plain) {
		return nil, fmt.Errorf("%w: splice [%d,%d) out of range for len %d", ErrInvalidOp, at, at+del, len(plain))
	}
	if !isUTF8Boundary(plain, at) || !isUTF8Boundary(plain, at+del) {
		return nil, fmt.Errorf("%w: splice [%d,%d) splits UTF-8 rune", ErrInvalidOp, at, at+del)
	}
	if del == 0 && ins == "" {
		return runs, nil
	}
	var inheritMarks []Mark
	if ins != "" && at > 0 {
		inheritMarks = marksAtByte(runs, at-1)
	}

	var out []Run
	offset := 0
	inserted := false
	for _, r := range runs {
		rStart := offset
		rEnd := offset + len(r.Text)
		offset = rEnd

		if rEnd <= at {
			out = append(out, r)
			continue
		}
		if rStart >= at+del {
			if !inserted && ins != "" {
				out = append(out, Run{Text: ins, Marks: cloneMarksDeep(inheritMarks)})
				inserted = true
			}
			out = append(out, r)
			continue
		}
		if rStart < at {
			out = append(out, Run{Text: r.Text[:at-rStart], Marks: cloneMarksDeep(r.Marks)})
		}
		if !inserted && ins != "" {
			out = append(out, Run{Text: ins, Marks: cloneMarksDeep(inheritMarks)})
			inserted = true
		}
		if rEnd > at+del {
			out = append(out, Run{Text: r.Text[at+del-rStart:], Marks: cloneMarksDeep(r.Marks)})
		}
	}
	if !inserted && ins != "" {
		out = append(out, Run{Text: ins, Marks: cloneMarksDeep(inheritMarks)})
	}
	return coalesceRuns(out), nil
}

func marksAtByte(runs []Run, bytePos int) []Mark {
	offset := 0
	for _, r := range runs {
		if bytePos >= offset && bytePos < offset+len(r.Text) {
			return r.Marks
		}
		offset += len(r.Text)
	}
	return nil
}

func applyFormatToRuns(runs []Run, start, end int, mark Mark, mode string) ([]Run, error) {
	plain := RunsPlainText(runs)
	if start < 0 || end < start || end > len(plain) {
		return nil, fmt.Errorf("%w: format [%d,%d) out of range for len %d", ErrInvalidOp, start, end, len(plain))
	}
	if !isUTF8Boundary(plain, start) || !isUTF8Boundary(plain, end) {
		return nil, fmt.Errorf("%w: format [%d,%d) splits UTF-8 rune", ErrInvalidOp, start, end)
	}
	if start == end {
		return runs, nil
	}

	var out []Run
	offset := 0
	for _, r := range runs {
		rStart := offset
		rEnd := offset + len(r.Text)
		offset = rEnd

		if rEnd <= start || rStart >= end {
			out = append(out, r)
			continue
		}
		if rStart < start {
			out = append(out, Run{Text: r.Text[:start-rStart], Marks: cloneMarksDeep(r.Marks)})
		}
		midStart := max(rStart, start)
		midEnd := min(rEnd, end)
		midMarks := mutateMarks(r.Marks, mark, mode)
		out = append(out, Run{Text: r.Text[midStart-rStart : midEnd-rStart], Marks: midMarks})
		if rEnd > end {
			out = append(out, Run{Text: r.Text[end-rStart:], Marks: cloneMarksDeep(r.Marks)})
		}
	}
	return coalesceRuns(out), nil
}

func mutateMarks(existing []Mark, mark Mark, mode string) []Mark {
	out := make([]Mark, 0, len(existing)+1)
	replaced := false
	for _, m := range existing {
		if m.Tag == mark.Tag {
			if mode == FormatAdd {
				out = append(out, Mark{Tag: mark.Tag, Args: cloneRawSlice(mark.Args)})
				replaced = true
			}
			continue
		}
		out = append(out, Mark{Tag: m.Tag, Args: cloneRawSlice(m.Args)})
	}
	if mode == FormatAdd && !replaced {
		out = append(out, Mark{Tag: mark.Tag, Args: cloneRawSlice(mark.Args)})
	}
	if len(out) == 0 {
		return nil
	}
	return out
}

func cloneRawSlice(in []json.RawMessage) []json.RawMessage {
	if len(in) == 0 {
		return nil
	}
	cp := make([]json.RawMessage, len(in))
	for i, r := range in {
		cp[i] = cloneRaw(r)
	}
	return cp
}

func splitRunsAt(runs []Run, at int) ([]Run, []Run, error) {
	plain := RunsPlainText(runs)
	if at < 0 || at > len(plain) {
		return nil, nil, fmt.Errorf("%w: split offset %d out of range for len %d", ErrInvalidOp, at, len(plain))
	}
	if !isUTF8Boundary(plain, at) {
		return nil, nil, fmt.Errorf("%w: split offset %d splits UTF-8 rune", ErrInvalidOp, at)
	}
	var left, right []Run
	offset := 0
	for _, r := range runs {
		rStart := offset
		rEnd := offset + len(r.Text)
		offset = rEnd
		if rEnd <= at {
			left = append(left, r)
		} else if rStart >= at {
			right = append(right, r)
		} else {
			left = append(left, Run{Text: r.Text[:at-rStart], Marks: cloneMarksDeep(r.Marks)})
			right = append(right, Run{Text: r.Text[at-rStart:], Marks: cloneMarksDeep(r.Marks)})
		}
	}
	return coalesceRuns(left), coalesceRuns(right), nil
}

func isUTF8Boundary(s string, pos int) bool {
	return pos == 0 || pos == len(s) || utf8.RuneStart(s[pos])
}

func validateChildPlacement(parentType, childType string) error {
	switch parentType {
	case "":
		if childType == BlockTableRow || childType == BlockTableCell || childType == BlockColumn {
			return fmt.Errorf("%w: %q cannot be placed at document root", ErrInvalidOp, childType)
		}
	case BlockTable:
		if childType != BlockTableRow {
			return fmt.Errorf("%w: table can only contain tr children, got %q", ErrInvalidOp, childType)
		}
	case BlockTableRow:
		if childType != BlockTableCell {
			return fmt.Errorf("%w: tr can only contain td children, got %q", ErrInvalidOp, childType)
		}
	case BlockColumns:
		if childType != BlockColumn {
			return fmt.Errorf("%w: columns can only contain col children, got %q", ErrInvalidOp, childType)
		}
	case BlockTableCell, BlockDivider, BlockCode, BlockMermaid, BlockImage, BlockRawMD:
		return fmt.Errorf("%w: %q cannot contain child blocks", ErrInvalidOp, parentType)
	default:
		if childType == BlockTableRow || childType == BlockTableCell || childType == BlockColumn {
			return fmt.Errorf("%w: %q cannot be placed inside %q", ErrInvalidOp, childType, parentType)
		}
	}
	return nil
}

func validateBlockSubtree(blk Block) error {
	for _, kid := range blk.Kids {
		if err := validateChildPlacement(blk.T, kid.T); err != nil {
			return err
		}
		if err := validateBlockSubtree(kid); err != nil {
			return err
		}
	}
	return nil
}

func collectBlockIDs(blocks []Block) map[string]bool {
	ids := map[string]bool{}
	var walk func([]Block)
	walk = func(list []Block) {
		for _, b := range list {
			if b.ID != "" {
				ids[b.ID] = true
			}
			if len(b.Kids) > 0 {
				walk(b.Kids)
			}
		}
	}
	walk(blocks)
	return ids
}

func findBlockPtr(blocks []Block, id string) *Block {
	for i := range blocks {
		if blocks[i].ID == id {
			return &blocks[i]
		}
		if len(blocks[i].Kids) > 0 {
			if found := findBlockPtr(blocks[i].Kids, id); found != nil {
				return found
			}
		}
	}
	return nil
}

func findBlockWithParentType(blocks []Block, parentType, id string) (string, *Block, bool) {
	for i := range blocks {
		if blocks[i].ID == id {
			return parentType, &blocks[i], true
		}
		if len(blocks[i].Kids) > 0 {
			if pt, found, ok := findBlockWithParentType(blocks[i].Kids, blocks[i].T, id); ok {
				return pt, found, true
			}
		}
	}
	return "", nil, false
}

func findBlockSlot(list *[]Block, parentID, parentType, id string) (string, string, *[]Block, int, bool) {
	for i := range *list {
		if (*list)[i].ID == id {
			return parentID, parentType, list, i, true
		}
		if len((*list)[i].Kids) > 0 {
			if pid, pt, slot, idx, ok := findBlockSlot(&(*list)[i].Kids, (*list)[i].ID, (*list)[i].T, id); ok {
				return pid, pt, slot, idx, true
			}
		}
	}
	return "", "", nil, -1, false
}

func targetChildrenPtr(doc *Doc, parentID string) (string, *[]Block, error) {
	if parentID == "" {
		return "", &doc.Blocks, nil
	}
	parent := findBlockPtr(doc.Blocks, parentID)
	if parent == nil {
		return "", nil, fmt.Errorf("%w: parent block %q not found", ErrInvalidOp, parentID)
	}
	return parent.T, &parent.Kids, nil
}

func removeBlock(list *[]Block, parentID, id string) (Block, string, bool) {
	for i := range *list {
		if (*list)[i].ID == id {
			blk := (*list)[i]
			*list = slices.Delete(*list, i, i+1)
			return blk, parentID, true
		}
		if len((*list)[i].Kids) > 0 {
			if blk, pid, ok := removeBlock(&(*list)[i].Kids, (*list)[i].ID, id); ok {
				return blk, pid, true
			}
		}
	}
	return Block{}, "", false
}

func clampIndex(idx, length int) int {
	if idx < 0 {
		return 0
	}
	if idx > length {
		return length
	}
	return idx
}
