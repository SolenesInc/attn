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

// homeAttnShare is the part of Home's first column that about's attn screen takes above Sessions. The
// screenshot tour's home-desktop scene (852 pt column) gives it 273 pt at 0.32; the screen takes 268 pt
// with its logo and the what's-new line (measured 2026-11-28 on a test instance).
const homeAttnShare = 0.32

type moduleScreen struct {
	Module string `json:"module"`
	Screen string `json:"screen"`
}

var (
	homeAttn         = moduleScreen{Module: "about", Screen: "attn"}
	homeSessions     = moduleScreen{Module: "sessions", Screen: "home"}
	homePullRequests = moduleScreen{Module: "pull-requests", Screen: "pull-requests"}
)

func (s moduleScreen) tile() layouttree.Node {
	params, _ := json.Marshal(s)
	return layouttree.Node{Type: "tile", TileID: "tile-module-" + s.Module + "-" + s.Screen, TileKind: string(layouttree.TileKindModule), TileParams: string(params)}
}

func HomeBuiltInTile(tile layouttree.TileLeaf) bool {
	var shown moduleScreen
	return tile.TileKind == string(layouttree.TileKindModule) && json.Unmarshal([]byte(tile.TileParams), &shown) == nil &&
		slices.Contains([]moduleScreen{homeAttn, homeSessions, homePullRequests}, shown)
}

func ResetHomeTree(tree layouttree.Node, newSplitID func() string) layouttree.Node {
	for _, tile := range layouttree.TileLeaves(tree) {
		if HomeBuiltInTile(tile) {
			tree, _ = layouttree.Remove(tree, tile.TileID)
		}
	}
	return layouttree.FromColumns(append(layouttree.Columns(HomeTree()), layouttree.Columns(tree)...), newSplitID)
}

func HomeTree() layouttree.Node {
	return layouttree.Node{
		Type: "split", SplitID: "home-row", Direction: layouttree.DirectionVertical, Ratio: 0.5, RatioMode: layouttree.RatioModeAutomatic,
		Children: []layouttree.Node{
			{
				Type: "split", SplitID: "home-first-column", Direction: layouttree.DirectionHorizontal, Ratio: homeAttnShare, RatioLocked: true,
				Children: []layouttree.Node{homeAttn.tile(), homeSessions.tile()},
			},
			homePullRequests.tile(),
		},
	}
}
