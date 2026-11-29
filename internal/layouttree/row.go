package layouttree

import "slices"

func Columns(tree Node) []Node {
	if tree.Type == "" {
		return nil
	}
	if tree.Type == "split" && tree.Direction == DirectionVertical && len(tree.Children) == 2 {
		return append(Columns(tree.Children[0]), Columns(tree.Children[1])...)
	}
	return []Node{tree}
}

func FromColumns(columns []Node, newSplitID func() string) Node {
	if len(columns) == 0 {
		return Node{}
	}
	tree := columns[len(columns)-1]
	for i := len(columns) - 2; i >= 0; i-- {
		tree = Node{
			Type:      "split",
			SplitID:   newSplitID(),
			Direction: DirectionVertical,
			Ratio:     1 / float64(len(columns)-i),
			RatioMode: RatioModeAutomatic,
			Children:  []Node{columns[i], tree},
		}
	}
	return tree
}

func ColumnOf(tree Node, leafID string) (index int, ok bool) {
	for i, column := range Columns(tree) {
		if _, found := findLeaf(column, leafID); found {
			return i, true
		}
	}
	return 0, false
}

func SameColumn(tree Node, leafID, otherLeafID string) bool {
	at, ok := ColumnOf(tree, leafID)
	otherAt, otherOK := ColumnOf(tree, otherLeafID)
	return ok && otherOK && at == otherAt
}

func NextInPosition(previous Node, leafID string, live map[string]bool, history []string) string {
	at, ok := ColumnOf(previous, leafID)
	if !ok {
		return ""
	}
	columns := Columns(previous)
	stack := LeafIDs(columns[at])
	position := slices.Index(stack, leafID)
	for _, id := range stack[position+1:] {
		if live[id] {
			return id
		}
	}
	for _, id := range slices.Backward(stack[:position]) {
		if live[id] {
			return id
		}
	}
	for _, column := range columns[at+1:] {
		if id := mostRecentlyUsedLeaf(column, live, history); id != "" {
			return id
		}
	}
	for _, column := range slices.Backward(columns[:at]) {
		if id := mostRecentlyUsedLeaf(column, live, history); id != "" {
			return id
		}
	}
	return ""
}

func mostRecentlyUsedLeaf(column Node, live map[string]bool, history []string) string {
	leaves := slices.DeleteFunc(LeafIDs(column), func(id string) bool { return !live[id] })
	for _, id := range history {
		if slices.Contains(leaves, id) {
			return id
		}
	}
	if len(leaves) > 0 {
		return leaves[0]
	}
	return ""
}

func SetWantedWidth(tree Node, leafID string, width WantedWidth) (Node, bool) {
	at, ok := ColumnOf(tree, leafID)
	if !ok {
		return tree, false
	}
	stack := LeafIDs(Columns(tree)[at])
	for _, id := range stack {
		var wanted WantedWidth
		if id == stack[0] {
			wanted = width
		}
		target := isLeafWithID(id)
		tree, _ = rewriteFirst(tree, func(candidate Node) (Node, bool) {
			if !target(candidate) {
				return candidate, false
			}
			candidate.WantedWidth = wanted
			return candidate, true
		})
	}
	return tree, true
}

func columnWantedWidth(tree Node, leafID string) WantedWidth {
	at, ok := ColumnOf(tree, leafID)
	if !ok {
		return WantedWidth{}
	}
	first, _ := findLeaf(tree, LeafIDs(Columns(tree)[at])[0])
	return first.WantedWidth
}

func takeLeafFromColumn(tree Node, leafID string) (rest, leaf Node, ok bool) {
	leaf, ok = findLeaf(tree, leafID)
	if !ok {
		return tree, Node{}, false
	}
	wanted := columnWantedWidth(tree, leafID)
	at, _ := ColumnOf(tree, leafID)
	stayers := slices.DeleteFunc(LeafIDs(Columns(tree)[at]), func(id string) bool { return id == leafID })
	rest, _ = Remove(tree, leafID)
	if len(stayers) == 0 {
		return rest, leaf, true
	}
	leaf.WantedWidth = WantedWidth{}
	rest, _ = SetWantedWidth(rest, stayers[0], wanted)
	return rest, leaf, true
}

func PlaceColumn(tree Node, anchorLeafID string, before bool, column Node, newSplitID func() string) (Node, bool) {
	columns := Columns(tree)
	at := len(columns)
	if before {
		at = 0
	}
	if anchorLeafID != "" {
		anchor, ok := ColumnOf(tree, anchorLeafID)
		if !ok {
			return tree, false
		}
		at = anchor
		if !before {
			at++
		}
	}
	return FromColumns(slices.Insert(columns, at, column), newSplitID), true
}

type RowMove struct {
	LeafID      string
	AnchorID    string
	WholeColumn bool
	Direction   Direction
	Before      bool
	Ratio       float64
	NewSplitID  func() string
}

func (m RowMove) take(tree Node) (rest, moved Node, ok bool) {
	if !m.WholeColumn {
		return takeLeafFromColumn(tree, m.LeafID)
	}
	at, ok := ColumnOf(tree, m.LeafID)
	if !ok {
		return tree, Node{}, false
	}
	moved = Columns(tree)[at]
	rest = tree
	for _, id := range LeafIDs(moved) {
		rest, _ = Remove(rest, id)
	}
	return rest, moved, true
}

func (m RowMove) place(tree, moved Node) (Node, bool) {
	if m.Direction == DirectionHorizontal && m.AnchorID != "" {
		return insertBesideLeaf(tree, m.AnchorID, newPlacement(m.Direction, m.Before, m.NewSplitID(), m.Ratio), moved)
	}
	return PlaceColumn(tree, m.AnchorID, m.Before, moved, m.NewSplitID)
}

func MoveWithinRow(tree Node, m RowMove) (Node, bool) {
	if !m.WholeColumn && m.LeafID == m.AnchorID {
		return tree, false
	}
	rest, moved, ok := m.take(tree)
	if !ok {
		return tree, false
	}
	next, ok := m.place(rest, moved)
	if !ok {
		return tree, false
	}
	return next, true
}

type MovedLeaf struct {
	From string
	To   string
}

type RowMoveBetweenLayouts struct {
	SourceLayout Node
	TargetLayout Node
	Moved        []MovedLeaf
}

func MoveBetweenRows(source, target Node, m RowMove, conflictSuffix string) (RowMoveBetweenLayouts, bool) {
	rest, moved, ok := m.take(source)
	if !ok {
		return RowMoveBetweenLayouts{}, false
	}
	var leaves []MovedLeaf
	moved = renamedSubtreeToAvoid(target, moved, conflictSuffix, &leaves)
	next, ok := m.place(target, moved)
	if !ok {
		return RowMoveBetweenLayouts{}, false
	}
	return RowMoveBetweenLayouts{SourceLayout: rest, TargetLayout: next, Moved: leaves}, true
}

func renamedSubtreeToAvoid(target, node Node, conflictSuffix string, leaves *[]MovedLeaf) Node {
	if isLeaf(node) {
		renamed := renamedToAvoid(target, node, conflictSuffix)
		*leaves = append(*leaves, MovedLeaf{From: leafIDOf(node), To: leafIDOf(renamed)})
		return renamed
	}
	children := slices.Clone(node.Children)
	for i, child := range children {
		children[i] = renamedSubtreeToAvoid(target, child, conflictSuffix, leaves)
	}
	node.Children = children
	return node
}

type stacked struct {
	node   Node
	height float64
}

// MoveInStack trades leafID's place with the tile above it, or below it when down, in its
// column. Every tile keeps its height: the column's splits are laid again as one chain, with
// the column's split ids, automatic while none of them was set by hand and locked to each
// height otherwise. The column's wanted width stays on whichever tile ends up first.
func MoveInStack(tree Node, leafID string, down bool) (Node, bool) {
	at, ok := ColumnOf(tree, leafID)
	if !ok {
		return tree, false
	}
	column := Columns(tree)[at]
	var items []stacked
	var ids []string
	locked := false
	stackOf(column, 1, &items, &ids, &locked)
	from := slices.IndexFunc(items, func(s stacked) bool { return HasLeaf(s.node, leafID) })
	step := -1
	if down {
		step = 1
	}
	to := from + step
	for to >= 0 && to < len(items) && len(MainLeafIDs(items[to].node)) == 0 {
		to += step
	}
	if to < 0 || to >= len(items) {
		return tree, false
	}
	wanted := columnWantedWidth(tree, leafID)
	items[from], items[to] = items[to], items[from]
	restacked := restack(items, ids, locked)
	next, _ := rewriteFirst(tree, func(candidate Node) (Node, bool) {
		if candidate.Type != "split" || candidate.SplitID != column.SplitID {
			return candidate, false
		}
		return restacked, true
	})
	next, _ = SetWantedWidth(next, leafID, wanted)
	return Rebalance(next), true
}

func stackOf(node Node, height float64, items *[]stacked, ids *[]string, locked *bool) {
	if node.Type != "split" || node.Direction != DirectionHorizontal || len(node.Children) < 2 {
		*items = append(*items, stacked{node: node, height: height})
		return
	}
	*ids = append(*ids, node.SplitID)
	*locked = *locked || node.RatioLocked
	ratio := ratioOrDefault(node.Ratio)
	stackOf(node.Children[0], height*ratio, items, ids, locked)
	stackOf(node.Children[1], height*(1-ratio), items, ids, locked)
}

func restack(items []stacked, ids []string, locked bool) Node {
	if len(items) == 1 {
		return items[0].node
	}
	total := 0.0
	for _, item := range items {
		total += item.height
	}
	split := Node{
		Type:      "split",
		SplitID:   ids[0],
		Direction: DirectionHorizontal,
		Ratio:     items[0].height / total,
		RatioMode: RatioModeAutomatic,
		Children:  []Node{items[0].node, restack(items[1:], ids[1:], locked)},
	}
	if locked {
		split.RatioLocked = true
		split.RatioMode = RatioModePreferred
	}
	return split
}
