package profiles

import (
	"encoding/json"
	"slices"

	"github.com/victorarias/attn/internal/layouttree"
)

type DesktopKind string

const (
	DesktopKindDesktop DesktopKind = "desktop"
	DesktopKindHome    DesktopKind = "home"
)

const HomeDesktopLabel = "Home"

func HomeDesktopID(profileID string) string {
	return profileID + "/home"
}

// homeAttnShare is the part of Home's first column the attn view takes above Sessions. The screenshot
// tour's home-desktop scene (852 pt column) gives attn 273 pt at 0.32; its view takes 268 pt with
// its logo and the what's-new line (measured 2026-11-28 on a test instance).
const homeAttnShare = 0.32

var BuiltInViews = []string{"attn", "sessions", "pull-requests"}

type HomeBuiltIn struct {
	View   string
	Module string
	Screen string
}

var HomeBuiltIns = []HomeBuiltIn{
	{View: "attn", Module: "about", Screen: "attn"},
	{View: "sessions", Module: "sessions", Screen: "sessions"},
	{View: "pull-requests", Module: "pull-requests", Screen: "pull-requests"},
}

type namedView struct {
	View string `json:"view"`
}

type namedModuleScreen struct {
	Module string `json:"module"`
	Screen string `json:"screen"`
}

func ViewParams(view string) string {
	encoded, _ := json.Marshal(namedView{View: view})
	return string(encoded)
}

func ViewNamed(params string) (string, bool) {
	var named namedView
	if json.Unmarshal([]byte(params), &named) != nil || named.View == "" {
		return "", false
	}
	return named.View, true
}

func ModuleParams(module, screen string) string {
	encoded, _ := json.Marshal(namedModuleScreen{Module: module, Screen: screen})
	return string(encoded)
}

func ModuleScreenNamed(params string) (string, string, bool) {
	var named namedModuleScreen
	if json.Unmarshal([]byte(params), &named) != nil || named.Module == "" || named.Screen == "" {
		return "", "", false
	}
	return named.Module, named.Screen, true
}

func HomeModuleTileID(module, screen string) string {
	return "tile-module-" + module + "-" + screen
}

func ViewTile(tile layouttree.TileLeaf) bool {
	view, named := ViewNamed(tile.TileParams)
	return tile.TileKind == string(layouttree.TileKindMarkdown) && named && slices.Contains(BuiltInViews, view)
}

func HomeModuleTile(tile layouttree.TileLeaf) bool {
	if tile.TileKind != string(layouttree.TileKindModule) {
		return false
	}
	module, screen, ok := ModuleScreenNamed(tile.TileParams)
	if !ok {
		return false
	}
	for _, b := range HomeBuiltIns {
		if b.Module == module && b.Screen == screen {
			return true
		}
	}
	return false
}

func HomeBuiltInTile(tile layouttree.TileLeaf) bool {
	return ViewTile(tile) || HomeModuleTile(tile)
}

func ResetHomeTree(tree layouttree.Node, newSplitID func() string) layouttree.Node {
	return ResetHomeTreeFor(tree, false, newSplitID)
}

func ResetHomeTreeFor(tree layouttree.Node, useModules bool, newSplitID func() string) layouttree.Node {
	for _, tile := range layouttree.TileLeaves(tree) {
		if HomeBuiltInTile(tile) {
			tree, _ = layouttree.Remove(tree, tile.TileID)
		}
	}
	base := HomeTree()
	if useModules {
		base = HomeModuleTree()
	}
	return layouttree.FromColumns(append(layouttree.Columns(base), layouttree.Columns(tree)...), newSplitID)
}

func HomeTree() layouttree.Node {
	return homeTreeWith(func(b HomeBuiltIn) layouttree.Node {
		return layouttree.Node{Type: "tile", TileID: "tile-view-" + b.View, TileKind: string(layouttree.TileKindMarkdown), TileParams: ViewParams(b.View)}
	})
}

func HomeModuleTree() layouttree.Node {
	return homeTreeWith(func(b HomeBuiltIn) layouttree.Node {
		return layouttree.Node{Type: "tile", TileID: HomeModuleTileID(b.Module, b.Screen), TileKind: string(layouttree.TileKindModule), TileParams: ModuleParams(b.Module, b.Screen)}
	})
}

func homeTreeWith(tile func(HomeBuiltIn) layouttree.Node) layouttree.Node {
	return layouttree.Node{
		Type: "split", SplitID: "home-row", Direction: layouttree.DirectionVertical, Ratio: 0.5, RatioMode: layouttree.RatioModeAutomatic,
		Children: []layouttree.Node{
			{
				Type: "split", SplitID: "home-first-column", Direction: layouttree.DirectionHorizontal, Ratio: homeAttnShare, RatioLocked: true,
				Children: []layouttree.Node{tile(HomeBuiltIns[0]), tile(HomeBuiltIns[1])},
			},
			tile(HomeBuiltIns[2]),
		},
	}
}

func SwapHomeBuiltIns(tree layouttree.Node, activeID string, useModules bool) (layouttree.Node, string, bool) {
	changed := false
	nextActive := activeID
	var walk func(n layouttree.Node) layouttree.Node
	walk = func(n layouttree.Node) layouttree.Node {
		if n.Type == "split" {
			children := make([]layouttree.Node, len(n.Children))
			for i, c := range n.Children {
				children[i] = walk(c)
			}
			n.Children = children
			return n
		}
		if n.Type != "tile" {
			return n
		}
		if useModules && n.TileKind == string(layouttree.TileKindMarkdown) {
			if view, ok := ViewNamed(n.TileParams); ok {
				for _, b := range HomeBuiltIns {
					if b.View == view {
						oldID := n.TileID
						n.TileID = HomeModuleTileID(b.Module, b.Screen)
						n.TileKind = string(layouttree.TileKindModule)
						n.TileParams = ModuleParams(b.Module, b.Screen)
						if nextActive == oldID {
							nextActive = n.TileID
						}
						changed = true
						return n
					}
				}
			}
		}
		if !useModules && n.TileKind == string(layouttree.TileKindModule) {
			if module, screen, ok := ModuleScreenNamed(n.TileParams); ok {
				for _, b := range HomeBuiltIns {
					if b.Module == module && b.Screen == screen {
						oldID := n.TileID
						n.TileID = "tile-view-" + b.View
						n.TileKind = string(layouttree.TileKindMarkdown)
						n.TileParams = ViewParams(b.View)
						if nextActive == oldID {
							nextActive = n.TileID
						}
						changed = true
						return n
					}
				}
			}
		}
		return n
	}
	return walk(tree), nextActive, changed
}
