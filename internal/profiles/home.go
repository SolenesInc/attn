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
	{View: "sessions"},
	{View: "pull-requests", Module: "pull-requests", Screen: "pull-requests"},
}

func HomeModuleInPlaceOf(view string) (string, bool) {
	at := slices.IndexFunc(HomeBuiltIns, func(b HomeBuiltIn) bool { return b.View == view })
	if at < 0 {
		return "", false
	}
	return HomeBuiltIns[at].Module, HomeBuiltIns[at].hasModule()
}

func (b HomeBuiltIn) hasModule() bool { return b.Module != "" }

func (b HomeBuiltIn) tile(useModules bool) layouttree.TileLeaf {
	if useModules && b.hasModule() {
		return b.moduleTile()
	}
	return b.viewTile()
}

func (b HomeBuiltIn) viewTile() layouttree.TileLeaf {
	return layouttree.TileLeaf{TileID: "tile-view-" + b.View, TileKind: string(layouttree.TileKindMarkdown), TileParams: ViewParams(b.View)}
}

func (b HomeBuiltIn) moduleTile() layouttree.TileLeaf {
	return layouttree.TileLeaf{TileID: HomeModuleTileID(b.Module, b.Screen), TileKind: string(layouttree.TileKindModule), TileParams: ModuleParams(b.Module, b.Screen)}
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

func ResetHomeTree(tree layouttree.Node, useModules bool, newSplitID func() string) layouttree.Node {
	for _, tile := range layouttree.TileLeaves(tree) {
		if HomeBuiltInTile(tile) {
			tree, _ = layouttree.Remove(tree, tile.TileID)
		}
	}
	return layouttree.FromColumns(append(layouttree.Columns(HomeTree(useModules)), layouttree.Columns(tree)...), newSplitID)
}

func HomeTree(useModules bool) layouttree.Node {
	tile := func(b HomeBuiltIn) layouttree.Node {
		shown := b.tile(useModules)
		return layouttree.Node{Type: "tile", TileID: shown.TileID, TileKind: shown.TileKind, TileParams: shown.TileParams}
	}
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
	for _, b := range HomeBuiltIns {
		if !b.hasModule() {
			continue
		}
		from, to := b.tile(!useModules), b.tile(useModules)
		for _, tile := range layouttree.TileLeaves(tree) {
			if !sameScreen(tile, from) {
				continue
			}
			if layouttree.HasTile(tree, to.TileID) {
				tree, _ = layouttree.Remove(tree, tile.TileID)
			} else {
				tree, _ = layouttree.ReplaceTile(tree, tile.TileID, to)
			}
			if activeID == tile.TileID {
				activeID = to.TileID
			}
			changed = true
		}
	}
	return tree, activeID, changed
}

func sameScreen(tile, builtIn layouttree.TileLeaf) bool {
	if tile.TileKind != builtIn.TileKind {
		return false
	}
	if tile.TileKind == string(layouttree.TileKindMarkdown) {
		view, named := ViewNamed(tile.TileParams)
		return named && ViewParams(view) == builtIn.TileParams
	}
	module, screen, named := ModuleScreenNamed(tile.TileParams)
	return named && ModuleParams(module, screen) == builtIn.TileParams
}
