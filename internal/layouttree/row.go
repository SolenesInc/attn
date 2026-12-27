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

func ColumnOf(tree Node, leafID string) (index int, ok bool) {
	for i, column := range Columns(tree) {
		if _, found := findLeaf(column, leafID); found {
			return i, true
		}
	}
	return 0, false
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

func SetColumnTraits(tree Node, leafID string, traits ColumnTraits) (Node, bool) {
	at, ok := ColumnOf(tree, leafID)
	if !ok {
		return tree, false
	}
	stack := LeafIDs(Columns(tree)[at])
	for _, id := range stack {
		var carried ColumnTraits
		if id == stack[0] {
			carried = traits
		}
		target := isLeafWithID(id)
		tree, _ = rewriteFirst(tree, func(candidate Node) (Node, bool) {
			if !target(candidate) {
				return candidate, false
			}
			candidate.ColumnTraits = carried
			return candidate, true
		})
	}
	return tree, true
}

func ColumnTraitsOf(tree Node, leafID string) ColumnTraits {
	at, ok := ColumnOf(tree, leafID)
	if !ok {
		return ColumnTraits{}
	}
	first, _ := findLeaf(tree, LeafIDs(Columns(tree)[at])[0])
	return first.ColumnTraits
}
