package layouttree

import (
	"fmt"
	"math"
	"slices"
	"testing"

	"pgregory.net/rapid"
)

func stackHeights(node Node, height float64, heights map[string]float64) {
	if node.Type == "split" && node.Direction == DirectionHorizontal {
		stackHeights(node.Children[0], height*node.Ratio, heights)
		stackHeights(node.Children[1], height*(1-node.Ratio), heights)
		return
	}
	heights[leafIDOf(node)] = height
}

func anyLocked(node Node) bool {
	if node.Type != "split" {
		return false
	}
	return node.RatioLocked || anyLocked(node.Children[0]) || anyLocked(node.Children[1])
}

func TestMovingATileInItsStackTradesPlacesWithItsNeighbourAndKeepsEveryHeight(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		stack := DefaultLayout("p0")
		count := rapid.IntRange(1, 6).Draw(t, "tiles")
		for i := 1; i < count; i++ {
			leaves := LeafIDs(stack)
			target := rapid.SampledFrom(leaves).Draw(t, "split")
			stack, _ = Split(stack, target, fmt.Sprintf("p%d", i), fmt.Sprintf("s%d", i), DirectionHorizontal, 0.5)
			stack = Rebalance(stack)
		}
		for _, id := range splitIDs(stack) {
			if rapid.Bool().Draw(t, "lock "+id) {
				stack, _ = SetSplitRatio(stack, id, rapid.Float64Range(0.05, 0.95).Draw(t, "ratio "+id))
			}
		}
		left := Node{Type: "pane", PaneID: "left", ColumnTraits: ColumnTraits{WantedCols: 70}}
		stack, _ = SetColumnTraits(Node{Type: "split", SplitID: "row", Direction: DirectionVertical, Ratio: 0.3, RatioLocked: true, RatioMode: RatioModePreferred, Children: []Node{left, stack}}, "p0", ColumnTraits{WantedCols: 90})
		tree := stack
		order := LeafIDs(Columns(tree)[1])
		leaf := rapid.SampledFrom(order).Draw(t, "leaf")
		down := rapid.Bool().Draw(t, "down")
		before := map[string]float64{}
		stackHeights(Columns(tree)[1], 1, before)

		next, ok := MoveInStack(tree, leaf, down)

		at := slices.Index(order, leaf)
		to := at - 1
		if down {
			to = at + 1
		}
		if to < 0 || to >= len(order) {
			if ok {
				t.Fatalf("moving %s %v past its stack's end was accepted: %+v", leaf, down, next)
			}
			return
		}
		if !ok {
			t.Fatalf("moving %s (down=%v) in %v was refused", leaf, down, order)
		}
		checkWellFormed(t, next, "root")
		want := slices.Clone(order)
		want[at], want[to] = want[to], want[at]
		column := Columns(next)[1]
		if got := LeafIDs(column); !slices.Equal(got, want) {
			t.Fatalf("the stack reads %v, want %v", got, want)
		}
		after := map[string]float64{}
		stackHeights(column, 1, after)
		for id, height := range before {
			if math.Abs(after[id]-height) > 1e-9 {
				t.Fatalf("%s was %v of the column and is %v", id, height, after[id])
			}
		}
		if anyLocked(column) != anyLocked(Columns(tree)[1]) {
			t.Fatalf("the stack was locked=%v and is locked=%v", anyLocked(Columns(tree)[1]), anyLocked(column))
		}
		if !anyLocked(column) {
			checkChainsShareEqually(t, column)
		}
		if got := ColumnTraitsOf(next, leaf); got.WantedCols != 90 {
			t.Fatalf("the column wants %d columns, want 90", got.WantedCols)
		}
		if first, _ := findLeaf(next, want[0]); first.WantedCols != 90 {
			t.Fatalf("the stack's first tile %s holds %+v, want the column's width", want[0], first.ColumnTraits)
		}
		if l, _ := findLeaf(next, "left"); l.WantedCols != 70 || next.Ratio != 0.3 || next.SplitID != "row" {
			t.Fatalf("the other column changed: %+v", next)
		}
	})
}
