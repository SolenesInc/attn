package layouttree

import (
	"reflect"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestSetTileParamsIgnoresOutOfRangeTabShown(t *testing.T) {
	for _, shown := range []int{-1, 2} {
		tree := Node{
			Type:       "tile",
			TileID:     "tile-browser",
			TileKind:   string(TileKindBrowser),
			TileParams: "https://one.example/",
			Tabs: []Tab{
				{ID: "t1", URL: "https://one.example/"},
				{ID: "t2", URL: "https://two.example/"},
			},
			TabShown: shown,
		}
		next, ok := UpdateTileParams(tree, "tile-browser", "https://next.example/")
		if !ok {
			t.Fatalf("UpdateTileParams with TabShown=%d returned ok=false", shown)
		}
		if next.TileParams != "https://next.example/" {
			t.Errorf("TileParams = %q, want https://next.example/", next.TileParams)
		}
		if !reflect.DeepEqual(next.Tabs, tree.Tabs) {
			t.Errorf("Tabs = %+v, want unchanged %+v", next.Tabs, tree.Tabs)
		}
	}
}

func TestValidateEnforcesBrowserTabInvariants(t *testing.T) {
	twoTabs := []Tab{
		{ID: "t1", URL: "https://one.example/", Title: "One"},
		{ID: "t2", URL: "https://two.example/", Title: "Two"},
	}
	validBrowser := Node{
		Type:       "tile",
		TileID:     "tile-browser",
		TileKind:   string(TileKindBrowser),
		TileParams: "https://two.example/",
		Tabs:       twoTabs,
		TabShown:   1,
	}
	if err := Validate(validBrowser); err != nil {
		t.Fatalf("valid multi-tab browser tile failed Validate: %v", err)
	}
	singleBrowser := Node{
		Type:       "tile",
		TileID:     "tile-browser",
		TileKind:   string(TileKindBrowser),
		TileParams: "https://one.example/",
	}
	if err := Validate(singleBrowser); err != nil {
		t.Fatalf("valid single-tab browser tile failed Validate: %v", err)
	}

	for _, tc := range []struct {
		name string
		node Node
	}{
		{
			"pane with tabs",
			Node{Type: "pane", PaneID: "p1", Tabs: twoTabs},
		},
		{
			"pane with tab_shown",
			Node{Type: "pane", PaneID: "p1", TabShown: 1},
		},
		{
			"split with tabs",
			Node{
				Type:      "split",
				SplitID:   "s1",
				Direction: DirectionVertical,
				Ratio:     0.5,
				Tabs:      twoTabs,
				Children:  []Node{{Type: "pane", PaneID: "p1"}, {Type: "pane", PaneID: "p2"}},
			},
		},
		{
			"split with tab_shown",
			Node{
				Type:      "split",
				SplitID:   "s1",
				Direction: DirectionVertical,
				Ratio:     0.5,
				TabShown:  1,
				Children:  []Node{{Type: "pane", PaneID: "p1"}, {Type: "pane", PaneID: "p2"}},
			},
		},
		{
			"non-browser tile with tabs",
			Node{Type: "tile", TileID: "m1", TileKind: string(TileKindMarkdown), Tabs: twoTabs},
		},
		{
			"non-browser tile with tab_shown",
			Node{Type: "tile", TileID: "m1", TileKind: string(TileKindMarkdown), TabShown: 1},
		},
		{
			"empty root with tab_shown",
			Node{TabShown: 1},
		},
		{
			"browser tile with tab_shown and no tabs",
			Node{Type: "tile", TileID: "b1", TileKind: string(TileKindBrowser), TileParams: "https://one.example/", TabShown: 1},
		},
		{
			"browser tile with one tab",
			Node{
				Type:       "tile",
				TileID:     "b1",
				TileKind:   string(TileKindBrowser),
				TileParams: "https://one.example/",
				Tabs:       []Tab{{ID: "t1", URL: "https://one.example/"}},
			},
		},
		{
			"browser tile with negative tab_shown",
			Node{
				Type:       "tile",
				TileID:     "b1",
				TileKind:   string(TileKindBrowser),
				TileParams: "https://one.example/",
				Tabs:       twoTabs,
				TabShown:   -1,
			},
		},
		{
			"browser tile with tab_shown past end",
			Node{
				Type:       "tile",
				TileID:     "b1",
				TileKind:   string(TileKindBrowser),
				TileParams: "https://one.example/",
				Tabs:       twoTabs,
				TabShown:   2,
			},
		},
		{
			"browser tile with empty tab id",
			Node{
				Type:       "tile",
				TileID:     "b1",
				TileKind:   string(TileKindBrowser),
				TileParams: "https://one.example/",
				Tabs:       []Tab{{ID: " ", URL: "https://one.example/"}, {ID: "t2", URL: "https://two.example/"}},
			},
		},
		{
			"browser tile with padded tab id",
			Node{
				Type:       "tile",
				TileID:     "b1",
				TileKind:   string(TileKindBrowser),
				TileParams: "https://one.example/",
				Tabs:       []Tab{{ID: " t1 ", URL: "https://one.example/"}, {ID: "t2", URL: "https://two.example/"}},
			},
		},
		{
			"browser tile with duplicate tab ids",
			Node{
				Type:       "tile",
				TileID:     "b1",
				TileKind:   string(TileKindBrowser),
				TileParams: "https://one.example/",
				Tabs:       []Tab{{ID: "t1", URL: "https://one.example/"}, {ID: "t1", URL: "https://two.example/"}},
			},
		},
		{
			"browser tile with empty tab url",
			Node{
				Type:       "tile",
				TileID:     "b1",
				TileKind:   string(TileKindBrowser),
				TileParams: "https://one.example/",
				Tabs:       []Tab{{ID: "t1", URL: "https://one.example/"}, {ID: "t2", URL: "   "}},
			},
		},
		{
			"browser tile whose shown tab url differs from tile_params",
			Node{
				Type:       "tile",
				TileID:     "b1",
				TileKind:   string(TileKindBrowser),
				TileParams: "https://other.example/",
				Tabs:       twoTabs,
				TabShown:   1,
			},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if err := Validate(tc.node); err == nil {
				t.Errorf("Validate(%+v) = nil, want an error", tc.node)
			}
		})
	}
}

func TestTileToDockPreservesExistingTileFields(t *testing.T) {
	popped := &TileWindow{X: 10, Y: 20, Width: 500, Height: 400}
	existingTabs := []Tab{
		{ID: "t1", URL: "https://one.example/", Title: "One"},
		{ID: "t2", URL: "https://two.example/", Title: "Two"},
	}
	tree := Node{
		Type:      "split",
		SplitID:   "s1",
		Direction: DirectionVertical,
		Ratio:     0.5,
		Children: []Node{
			{Type: "pane", PaneID: "p1"},
			{
				Type:          "tile",
				TileID:        "tile-browser",
				TileKind:      string(TileKindBrowser),
				TileParams:    "https://two.example/",
				TileSessionID: protocol.SessionID("sess-1"),
				ShowRequests:  3,
				Tabs:          existingTabs,
				TabShown:      1,
				ColumnTraits:  ColumnTraits{WantedCols: 90, WantedAreaCols: 180, Accordion: true},
				Window:        popped,
			},
		},
	}

	next, ok := DockTile(tree, "p1", DirectionVertical, true, "s2", "tile-browser", string(TileKindBrowser), "https://three.example/", "", 0.4)
	if !ok {
		t.Fatalf("DockTile refused to re-dock existing browser tile")
	}
	if err := Validate(next); err != nil {
		t.Fatalf("re-docked tree failed Validate: %v", err)
	}
	docked, found := findLeaf(next, "tile-browser")
	if !found {
		t.Fatalf("re-docked tile not found")
	}
	if docked.TileSessionID != "sess-1" {
		t.Errorf("TileSessionID = %q, want sess-1", docked.TileSessionID)
	}
	if docked.ShowRequests != 3 {
		t.Errorf("ShowRequests = %d, want 3", docked.ShowRequests)
	}
	if docked.ColumnTraits != (ColumnTraits{WantedCols: 90, WantedAreaCols: 180, Accordion: true}) {
		t.Errorf("ColumnTraits = %+v, want preserved", docked.ColumnTraits)
	}
	if docked.Window == nil || *docked.Window != *popped {
		t.Errorf("Window = %+v, want %+v", docked.Window, popped)
	}
	if docked.TabShown != 1 || len(docked.Tabs) != 2 || docked.Tabs[1].URL != "https://three.example/" || docked.Tabs[0].URL != "https://one.example/" {
		t.Errorf("Tabs = %+v showing %d, want tab 1 updated to https://three.example/", docked.Tabs, docked.TabShown)
	}
	if existingTabs[1].URL != "https://two.example/" {
		t.Errorf("input tree tabs were mutated: %+v", existingTabs)
	}
}
