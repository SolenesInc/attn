package layouttree

import (
	"fmt"
	"maps"
	"math"
	"reflect"
	"slices"
	"sort"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"pgregory.net/rapid"
)

type tileMeta struct {
	kind    string
	params  string
	session string
}

type layoutModel struct {
	tree   Node
	panes  map[string]bool
	tiles  map[string]tileMeta
	popped map[string]TileWindow
	next   int
}

func (m *layoutModel) mint(prefix string) string {
	m.next++
	return fmt.Sprintf("%s%d", prefix, m.next)
}

func (m *layoutModel) leafIDs() []string {
	ids := make([]string, 0, len(m.panes)+len(m.tiles))
	for id := range m.panes {
		ids = append(ids, id)
	}
	for id := range m.tiles {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}

func (m *layoutModel) paneIDs() []string {
	ids := make([]string, 0, len(m.panes))
	for id := range m.panes {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}

func (m *layoutModel) tileIDs() []string {
	ids := make([]string, 0, len(m.tiles))
	for id := range m.tiles {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}

func cloneNode(node Node) Node {
	out := node
	if node.Children == nil {
		return out
	}
	out.Children = make([]Node, len(node.Children))
	for i, child := range node.Children {
		out.Children[i] = cloneNode(child)
	}
	return out
}

func checkWellFormed(t *rapid.T, node Node, path string) {
	switch node.Type {
	case "pane":
		if node.PaneID == "" {
			t.Fatalf("%s: a pane leaf has no pane id", path)
		}
		if len(node.Children) > 0 {
			t.Fatalf("%s: a pane leaf has %d children", path, len(node.Children))
		}
	case "tile":
		if node.TileID == "" || node.TileKind == "" {
			t.Fatalf("%s: a tile leaf has id %q and kind %q; both are required", path, node.TileID, node.TileKind)
		}
		if len(node.Children) > 0 {
			t.Fatalf("%s: a tile leaf has %d children", path, len(node.Children))
		}
	case "split":
		if len(node.Children) != 2 {
			t.Fatalf("%s: a split has %d children, want exactly 2", path, len(node.Children))
		}
		if node.Direction != DirectionVertical && node.Direction != DirectionHorizontal {
			t.Fatalf("%s: a split has direction %q", path, node.Direction)
		}
		if !(node.Ratio > 0 && node.Ratio < 1) {
			t.Fatalf("%s: a split has ratio %v, which collapses a side", path, node.Ratio)
		}
		checkWellFormed(t, node.Children[0], path+".0")
		checkWellFormed(t, node.Children[1], path+".1")
	default:
		t.Fatalf("%s: node type %q is not a pane, tile or split", path, node.Type)
	}
}

func checkChainsShareEqually(t *rapid.T, node Node) {
	if node.Type != "split" {
		return
	}
	if !node.RatioLocked {
		shares := chainShares(node, node.Direction, 1)
		for _, share := range shares {
			if math.Abs(share-shares[0]) > 1e-9 {
				t.Fatalf("split %q lays out a %s chain with shares %v; an automatic chain shares its space equally", node.SplitID, node.Direction, shares)
			}
		}
	}
	for _, child := range node.Children {
		checkChainsShareEqually(t, child)
	}
}

func tilesAlong(node Node, direction Direction) int {
	if node.Type != "split" || node.Direction != direction || len(node.Children) < 2 {
		return 1
	}
	return tilesAlong(node.Children[0], direction) + tilesAlong(node.Children[1], direction)
}

func chainShares(node Node, direction Direction, share float64) []float64 {
	if node.Type == "split" && node.Direction == direction && node.RatioLocked {
		tiles := tilesAlong(node, direction)
		return slices.Repeat([]float64{share / float64(tiles)}, tiles)
	}
	if node.Type != "split" || node.Direction != direction {
		return []float64{share}
	}
	return append(chainShares(node.Children[0], direction, share*node.Ratio), chainShares(node.Children[1], direction, share*(1-node.Ratio))...)
}

func splitIDs(node Node) []string {
	var ids []string
	var walk func(Node)
	walk = func(n Node) {
		if n.Type != "split" {
			return
		}
		ids = append(ids, n.SplitID)
		for _, child := range n.Children {
			walk(child)
		}
	}
	walk(node)
	sort.Strings(ids)
	return ids
}

func findSplit(node Node, splitID string) (Node, bool) {
	if node.Type != "split" {
		return Node{}, false
	}
	if node.SplitID == splitID {
		return node, true
	}
	for _, child := range node.Children {
		if found, ok := findSplit(child, splitID); ok {
			return found, true
		}
	}
	return Node{}, false
}

var (
	directions   = []Direction{DirectionVertical, DirectionHorizontal, "", "diagonal"}
	tileKinds    = []string{string(TileKindMarkdown), string(TileKindBrowser), string(TileKindSeed), string(TileKindNotebook), "  markdown  "}
	tileParams   = []string{"", "/tmp/notes.md", "  /tmp/spaced.md  ", "https://example.test"}
	tileSessions = []string{"", "sess-a", "  sess-b  "}
)

func drawRatio(t *rapid.T, label string) float64 {
	return rapid.Float64Range(-1, 2).Draw(t, label)
}

func TestLayoutStaysAWellFormedTreeUnderRandomOperations(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		root := "p0"
		m := &layoutModel{
			tree:   DefaultLayout(root),
			panes:  map[string]bool{root: true},
			tiles:  map[string]tileMeta{},
			popped: map[string]TileWindow{},
		}

		apply := func(t *rapid.T, op func(Node) (Node, bool)) (Node, bool) {
			before := cloneNode(m.tree)
			next, ok := op(m.tree)
			if !reflect.DeepEqual(m.tree, before) {
				t.Fatalf("the operation modified the layout it was given:\n got: %+v\nwant: %+v", m.tree, before)
			}
			return next, ok
		}

		t.Repeat(map[string]func(*rapid.T){
			"split_pane": func(t *rapid.T) {
				panes := m.paneIDs()
				if len(panes) == 0 {
					t.Skip("every terminal pane is closed; only tiles are left")
				}
				target := rapid.SampledFrom(panes).Draw(t, "target")
				newPane := m.mint("p")
				splitID := m.mint("s")
				direction := rapid.SampledFrom(directions).Draw(t, "direction")
				ratio := drawRatio(t, "ratio")

				next, ok := apply(t, func(n Node) (Node, bool) {
					return Split(n, target, newPane, splitID, direction, ratio)
				})
				if !ok {
					t.Fatalf("Split on pane %q, which is in the tree, reported no change", target)
				}
				m.tree = next
				m.panes[newPane] = true
			},

			"dock_tile": func(t *rapid.T) {
				anchor := rapid.SampledFrom(m.leafIDs()).Draw(t, "anchor")
				candidates := append([]string{""}, m.tileIDs()...)
				tileID := rapid.SampledFrom(candidates).Draw(t, "tile")
				if tileID == "" {
					tileID = m.mint("t")
				}
				if tileID == anchor {
					t.Skip("a tile cannot be docked against itself")
				}
				kind := rapid.SampledFrom(tileKinds).Draw(t, "kind")
				params := rapid.SampledFrom(tileParams).Draw(t, "params")
				session := rapid.SampledFrom(tileSessions).Draw(t, "session")
				splitID := m.mint("s")
				direction := rapid.SampledFrom(directions).Draw(t, "direction")
				before := rapid.Bool().Draw(t, "before")
				ratio := drawRatio(t, "ratio")

				next, ok := apply(t, func(n Node) (Node, bool) {
					return DockTile(n, anchor, direction, before, splitID, tileID, kind, params, protocol.SessionID(session), ratio)
				})
				if !ok {
					t.Fatalf("DockTile of %q against leaf %q, which is in the tree, was refused", tileID, anchor)
				}
				m.tree = next

				want := tileMeta{kind: strings.TrimSpace(kind), params: strings.TrimSpace(params), session: strings.TrimSpace(session)}
				if want.session == "" {
					if prev, ok := m.tiles[tileID]; ok {
						want.session = prev.session
					}
				}
				m.tiles[tileID] = want
			},

			"remove_leaf": func(t *rapid.T) {
				leaves := m.leafIDs()
				if len(leaves) < 2 {
					t.Skip("keeping the last leaf; an empty layout ends the workspace")
				}
				leaf := rapid.SampledFrom(leaves).Draw(t, "leaf")

				next, ok := apply(t, func(n Node) (Node, bool) { return Remove(n, leaf) })
				if !ok {
					t.Fatalf("Remove of %q, which is in the tree, reported nothing removed", leaf)
				}
				m.tree = next
				delete(m.panes, leaf)
				delete(m.tiles, leaf)
				delete(m.popped, leaf)
			},

			"pop_out": func(t *rapid.T) {
				leaf := rapid.SampledFrom(m.leafIDs()).Draw(t, "leaf")
				frame := TileWindow{
					X:      rapid.Float64Range(-2000, 4000).Draw(t, "x"),
					Y:      rapid.Float64Range(-2000, 4000).Draw(t, "y"),
					Width:  rapid.Float64Range(1, 4000).Draw(t, "width"),
					Height: rapid.Float64Range(1, 4000).Draw(t, "height"),
				}
				next, ok := apply(t, func(n Node) (Node, bool) { return PopOut(n, leaf, frame) })
				if !ok {
					t.Fatalf("PopOut of %q, which is in the tree, was refused", leaf)
				}
				if !reflect.DeepEqual(LeafIDs(next), LeafIDs(m.tree)) {
					t.Fatalf("popping out %q moved leaves from %v to %v", leaf, LeafIDs(m.tree), LeafIDs(next))
				}
				m.tree = next
				m.popped[leaf] = frame
			},

			"bring_back": func(t *rapid.T) {
				leaf := rapid.SampledFrom(m.leafIDs()).Draw(t, "leaf")
				next, ok := apply(t, func(n Node) (Node, bool) { return BringBack(n, leaf) })
				if !ok {
					t.Fatalf("BringBack of %q, which is in the tree, was refused", leaf)
				}
				if !reflect.DeepEqual(LeafIDs(next), LeafIDs(m.tree)) {
					t.Fatalf("bringing back %q moved leaves from %v to %v", leaf, LeafIDs(m.tree), LeafIDs(next))
				}
				m.tree = next
				delete(m.popped, leaf)
			},

			"update_tile": func(t *rapid.T) {
				ids := m.tileIDs()
				if len(ids) == 0 {
					t.Skip("no tile to rebind yet")
				}
				tileID := rapid.SampledFrom(ids).Draw(t, "tile")
				params := rapid.SampledFrom(tileParams).Draw(t, "params")
				session := rapid.SampledFrom(tileSessions).Draw(t, "session")

				next, ok := apply(t, func(n Node) (Node, bool) {
					return UpdateTileParams(n, tileID, params)
				})
				if !ok {
					t.Fatalf("UpdateTileParams on tile %q, which is in the tree, was refused", tileID)
				}
				m.tree = next

				next, ok = apply(t, func(n Node) (Node, bool) {
					return UpdateTileSessionID(n, tileID, protocol.SessionID(session))
				})
				if !ok {
					t.Fatalf("UpdateTileSessionID on tile %q, which is in the tree, was refused", tileID)
				}
				m.tree = next

				meta := m.tiles[tileID]
				meta.params = strings.TrimSpace(params)
				meta.session = strings.TrimSpace(session)
				m.tiles[tileID] = meta
			},

			"set_ratio": func(t *rapid.T) {
				ids := splitIDs(m.tree)
				if len(ids) == 0 {
					t.Skip("no split to resize yet")
				}
				splitID := rapid.SampledFrom(ids).Draw(t, "split")
				ratio := rapid.OneOf(rapid.Just(0.0), rapid.Float64Range(-1, 2)).Draw(t, "ratio")

				next, ok := apply(t, func(n Node) (Node, bool) { return SetSplitRatio(n, splitID, ratio) })
				if !ok {
					t.Fatalf("SetSplitRatio on split %q, which is in the tree, was refused", splitID)
				}
				m.tree = next

				split, found := findSplit(m.tree, splitID)
				if !found {
					t.Fatalf("split %q disappeared from the tree when its ratio was set", splitID)
				}
				if ratio == 0 {
					if split.RatioLocked {
						t.Fatalf("split %q is still locked after a ratio of 0 cleared it", splitID)
					}
					return
				}
				if !split.RatioLocked {
					t.Fatalf("split %q was resized by hand but is not locked; rebalancing will change it", splitID)
				}
				if want := min(max(ratio, 0.001), 0.999); split.Ratio != want {
					t.Fatalf("split %q was set to %v for %v, want %v: a ratio keeps its value inside the collapse margin and stops at it outside", splitID, split.Ratio, ratio, want)
				}
			},

			"rebalance": func(t *rapid.T) {
				rebalanced := Rebalance(m.tree)
				again := Rebalance(rebalanced)
				if !reflect.DeepEqual(rebalanced, again) {
					t.Fatalf("rebalancing is not idempotent:\nonce: %+v\ntwice: %+v", rebalanced, again)
				}
				checkChainsShareEqually(t, rebalanced)
				m.tree = rebalanced
			},

			"": func(t *rapid.T) {
				checkWellFormed(t, m.tree, "root")
				if err := Validate(m.tree); err != nil {
					t.Fatalf("a tree built only from transforms must validate: %v", err)
				}

				panes := PaneIDs(m.tree)
				tiles := TileIDs(m.tree)
				seen := make(map[string]bool, len(panes)+len(tiles))
				for _, id := range append(append([]string{}, panes...), tiles...) {
					if seen[id] {
						t.Fatalf("leaf %q appears twice in the tree; panes %v tiles %v", id, panes, tiles)
					}
					seen[id] = true
				}

				sort.Strings(panes)
				sort.Strings(tiles)
				if want := m.paneIDs(); !sameIDs(panes, want) {
					t.Fatalf("tree holds panes %v, want %v", panes, want)
				}
				if want := m.tileIDs(); !sameIDs(tiles, want) {
					t.Fatalf("tree holds tiles %v, want %v", tiles, want)
				}

				for _, id := range LeafIDs(m.tree) {
					leaf, _ := findLeaf(m.tree, id)
					want, popped := m.popped[id]
					if popped != (leaf.Window != nil) || (popped && *leaf.Window != want) {
						t.Fatalf("leaf %q has window %+v, want popped=%v at %+v", id, leaf.Window, popped, want)
					}
				}
				inMain := make(map[string]bool)
				for _, id := range MainLeafIDs(m.tree) {
					inMain[id] = true
				}
				for _, closing := range MainLeafIDs(m.tree) {
					stillInMain := maps.Clone(inMain)
					delete(stillInMain, closing)
					next := NextInPosition(m.tree, closing, stillInMain, nil)
					if next != "" && !stillInMain[next] {
						t.Fatalf("closing %q hands the active tile to %q, which main no longer shows", closing, next)
					}
					if next == "" && len(MainLeafIDs(m.tree)) > 1 {
						t.Fatalf("closing %q found no next tile though main still holds %v", closing, MainLeafIDs(m.tree))
					}
				}

				for _, leaf := range TileLeaves(m.tree) {
					want := m.tiles[leaf.TileID]
					got := tileMeta{kind: leaf.TileKind, params: leaf.TileParams, session: string(leaf.TileSessionID)}
					if got != want {
						t.Fatalf("tile %q carries %+v, want %+v", leaf.TileID, got, want)
					}
				}
			},
		})
	})
}

func sameIDs(got, want []string) bool {
	if len(got) != len(want) {
		return false
	}
	for i := range got {
		if got[i] != want[i] {
			return false
		}
	}
	return true
}
