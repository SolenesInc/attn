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

type namedView struct {
	View string `json:"view"`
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

func ViewTile(tile layouttree.TileLeaf) bool {
	view, named := ViewNamed(tile.TileParams)
	return tile.TileKind == string(layouttree.TileKindMarkdown) && named && slices.Contains(BuiltInViews, view)
}

func ResetHomeTree(tree layouttree.Node, newSplitID func() string) layouttree.Node {
	for _, tile := range layouttree.TileLeaves(tree) {
		if ViewTile(tile) {
			tree, _ = layouttree.Remove(tree, tile.TileID)
		}
	}
	return layouttree.FromColumns(append(layouttree.Columns(HomeTree()), layouttree.Columns(tree)...), newSplitID)
}

func HomeTree() layouttree.Node {
	view := func(name string) layouttree.Node {
		return layouttree.Node{Type: "tile", TileID: "tile-view-" + name, TileKind: string(layouttree.TileKindMarkdown), TileParams: ViewParams(name)}
	}
	return layouttree.Node{
		Type: "split", SplitID: "home-row", Direction: layouttree.DirectionVertical, Ratio: 0.5, RatioMode: layouttree.RatioModeAutomatic,
		Children: []layouttree.Node{
			{
				Type: "split", SplitID: "home-first-column", Direction: layouttree.DirectionHorizontal, Ratio: homeAttnShare, RatioLocked: true,
				Children: []layouttree.Node{view("attn"), view("sessions")},
			},
			view("pull-requests"),
		},
	}
}
