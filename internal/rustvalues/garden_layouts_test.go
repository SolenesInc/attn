package rustvalues

import (
	"fmt"
	"math/rand/v2"
	"os"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profilemigration"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

func counting(prefix string) func() string {
	made := 0
	return func() string {
		made++
		return fmt.Sprint(prefix, made)
	}
}

func float(text string) float64 {
	value, err := strconv.ParseFloat(text, 64)
	if err != nil {
		panic(err)
	}
	return value
}

func number(text string) int {
	value, err := strconv.Atoi(text)
	if err != nil {
		panic(err)
	}
	return value
}

func outlined(node layouttree.Node) string {
	traits := ""
	if node.ColumnTraits != (layouttree.ColumnTraits{}) {
		traits = fmt.Sprintf("{%d %d %v}", node.WantedCols, node.WantedAreaCols, node.Accordion)
	}
	if node.Window != nil {
		traits += fmt.Sprintf("@%v", node.Window.X)
	}
	switch node.Type {
	case "":
		return "-"
	case "pane":
		return node.PaneID + traits
	case "tile":
		return fmt.Sprintf("%s:%s:%s:%s:%d:%d/%d%s", node.TileID, node.TileKind, node.TileParams, node.TileSessionID, node.ShowRequests, node.TabShown, len(node.Tabs), traits)
	}
	children := make([]string, 0, len(node.Children))
	for _, child := range node.Children {
		children = append(children, outlined(child))
	}
	locked := ""
	if node.RatioLocked {
		locked = "!"
	}
	return fmt.Sprintf("%s%s%s[%s %s %s](%s)", node.Type, traits, locked, node.SplitID, node.Direction, strconv.FormatFloat(node.Ratio, 'f', 6, 64)+string(node.RatioMode), strings.Join(children, " "))
}

type layouts struct {
	tree, other layouttree.Node
	splits      func() string
}

func (l *layouts) take(step []string) (string, bool) {
	direction := func(at int) layouttree.Direction { return layouttree.Direction(step[at]) }
	set := func(next layouttree.Node, ok bool) (string, bool) {
		l.tree = next
		return "", ok
	}
	move := func(from int) layouttree.RowMove {
		return layouttree.RowMove{LeafID: step[from], AnchorID: step[from+1], WholeColumn: step[from+2] == "whole", Direction: direction(from + 3), Before: step[from+4] == "before", Ratio: float(step[from+5]), NewSplitID: l.splits}
	}
	switch step[0] {
	case "split":
		return set(layouttree.Split(l.tree, step[1], step[2], l.splits(), direction(3), float(step[4])))
	case "dock":
		return set(layouttree.DockTile(l.tree, step[1], direction(2), step[3] == "before", l.splits(), step[4], "browser", "p", "s-1", float(step[5])))
	case "dock_column":
		return set(layouttree.DockTileBesideColumn(l.tree, step[1], step[2] == "before", l.splits, step[3], "markdown", "/a", ""))
	case "column":
		return set(layouttree.PlaceColumn(l.tree, step[1], step[2] == "before", layouttree.DefaultLayout(step[3]), l.splits))
	case "remove":
		return set(layouttree.Remove(l.tree, step[1]))
	case "ratio":
		return set(layouttree.SetSplitRatio(l.tree, step[1], float(step[2])))
	case "row":
		return set(layouttree.MoveWithinRow(l.tree, move(1)))
	case "stack":
		return set(layouttree.MoveInStack(l.tree, step[1], step[2] == "down"))
	case "traits":
		return set(layouttree.SetColumnTraits(l.tree, step[1], layouttree.ColumnTraits{WantedCols: number(step[2]), WantedAreaCols: number(step[3]), Accordion: step[2] == "0"}))
	case "pop":
		return set(layouttree.PopOut(l.tree, step[1], layouttree.TileWindow{X: float(step[2]), Width: 3}))
	case "back":
		return set(layouttree.BringBack(l.tree, step[1]))
	case "show":
		return set(layouttree.RequestTileShow(l.tree, step[1]))
	case "session":
		return set(layouttree.UpdateTileSessionID(l.tree, step[1], protocol.SessionID(step[2])))
	case "params":
		return set(layouttree.UpdateTileParams(l.tree, step[1], step[2]))
	case "replace":
		return set(layouttree.ReplaceTile(l.tree, step[1], layouttree.TileLeaf{TileID: step[2], TileKind: "seed", TileParams: "r"}))
	case "tabs":
		var tabs []layouttree.Tab
		for i := range number(step[2]) {
			tabs = append(tabs, layouttree.Tab{ID: fmt.Sprint("tab", i), URL: "u<&>", Pinned: i == 1})
		}
		return set(layouttree.UpdateTileTabs(l.tree, step[1], tabs, number(step[3])))
	case "rebalance":
		return set(layouttree.Rebalance(l.tree), true)
	case "swap":
		l.tree, l.other = l.other, l.tree
		return "", true
	case "leave":
		moved, ok := layouttree.MoveLeafBetweenLayouts(l.tree, l.other, step[1], step[2], l.splits(), direction(3), step[4] == "before", float(step[5]), step[6])
		if !ok {
			return "", false
		}
		l.tree, l.other = moved.SourceLayout, moved.TargetLayout
		return fmt.Sprint(" ", moved.FinalLeafID, " ", outlined(moved.Leaf)), true
	case "leave_row":
		moved, ok := layouttree.MoveBetweenRows(l.tree, l.other, move(1), step[7])
		if !ok {
			return "", false
		}
		l.tree, l.other = moved.SourceLayout, moved.TargetLayout
		return fmt.Sprint(" ", moved.Moved), true
	}
	panic(step[0])
}

func looked(tree layouttree.Node, names []string) string {
	var out strings.Builder
	line := func(values ...any) { fmt.Fprintln(&out, values...) }
	line("leaves", layouttree.LeafIDs(tree), layouttree.PaneIDs(tree), layouttree.TileIDs(tree), layouttree.MainLeafIDs(tree), layouttree.LayoutEmpty(tree))
	for _, column := range layouttree.Columns(tree) {
		line("column", layouttree.LeafIDs(column))
	}
	for at, id := range names {
		surviving := map[string]bool{}
		for i, other := range names {
			if i != at && (i+at)%3 != 0 {
				surviving[other] = true
			}
		}
		column, ok := layouttree.ColumnOf(tree, id)
		fraction, tile := layouttree.TileFractionByID(tree, id)
		line(id, layouttree.HasPane(tree, id), layouttree.HasTile(tree, id), layouttree.HasLeaf(tree, id), layouttree.Popped(tree, id), column, ok,
			strconv.FormatFloat(fraction, 'f', 6, 64), tile, layouttree.SameColumn(tree, id, names[0]), layouttree.ColumnTraitsOf(tree, id),
			strconv.Quote(layouttree.LeftNeighbour(tree, id, surviving)), strconv.Quote(layouttree.NextInPosition(tree, id, surviving, names[at/2:])))
	}
	line(or("valid", layouttree.Validate(tree)))
	return out.String()
}

var leafNames = []string{"a", "b", "c", "d", "e", "f", "t1", "t2", "t3"}

func aStep(r *rand.Rand) []string {
	leaf := func() string { return pick(append([]string{"absent"}, leafNames...)...)(r) }
	tile := func() string { return pick("t1", "t2", "t3", "a", "absent")(r) }
	direction := pick("vertical", "horizontal", "horizontal", "")
	side := pick("before", "after")
	ratio := pick("0", "0.5", "0.25", "0.8", "1", "-1")
	anchor := func() string {
		if r.IntN(4) == 0 {
			return ""
		}
		return leaf()
	}
	row := func() []string {
		return []string{leaf(), anchor(), pick("whole", "leaf", "leaf")(r), direction(r), side(r), ratio(r)}
	}
	return []func() []string{
		func() []string { return []string{"split", leaf(), leaf(), direction(r), ratio(r)} },
		func() []string { return []string{"split", leaf(), leaf(), direction(r), ratio(r)} },
		func() []string { return []string{"dock", anchor(), direction(r), side(r), tile(), ratio(r)} },
		func() []string { return []string{"dock_column", anchor(), side(r), tile()} },
		func() []string { return []string{"column", anchor(), side(r), leaf()} },
		func() []string { return []string{"column", "", side(r), leaf()} },
		func() []string { return []string{"remove", leaf()} },
		func() []string {
			return []string{"ratio", pick("s1", "s2", "s3", "s4", "s5", "none")(r), ratio(r)}
		},
		func() []string { return append([]string{"row"}, row()...) },
		func() []string { return append([]string{"row"}, row()...) },
		func() []string { return append([]string{"row"}, row()...) },
		func() []string { return []string{"stack", leaf(), pick("down", "up")(r)} },
		func() []string {
			return []string{"traits", leaf(), pick("0", "80", "120")(r), pick("0", "200")(r)}
		},
		func() []string { return []string{"pop", leaf(), pick("1", "2.5")(r)} },
		func() []string { return []string{"back", leaf()} },
		func() []string { return []string{"show", tile()} },
		func() []string { return []string{"session", tile(), pick("", "s-2")(r)} },
		func() []string { return []string{"params", tile(), pick("", "/b")(r)} },
		func() []string { return []string{"replace", tile(), pick("t1", "t2", "t3", "t4")(r)} },
		func() []string {
			return []string{"tabs", tile(), pick("0", "1", "3")(r), pick("0", "2", "9", "-1")(r)}
		},
		func() []string { return []string{"rebalance"} },
		func() []string { return []string{"swap"} },
		func() []string {
			return []string{"leave", leaf(), anchor(), direction(r), side(r), ratio(r), pick("", "moved")(r)}
		},
		func() []string { return append(append([]string{"leave_row"}, row()...), pick("", "moved")(r)) },
	}[r.IntN(24)]()
}

func aTree(r *rand.Rand, names ...string) layouttree.Node {
	l := layouts{tree: layouttree.DefaultLayout(names[0]), splits: counting("w")}
	for i, name := range names[1:] {
		direction := pick("vertical", "vertical", "horizontal")(r)
		l.tree, _ = layouttree.Split(l.tree, names[r.IntN(i+1)], name, l.splits(), layouttree.Direction(direction), 0.5)
	}
	return l.tree
}

func madeUpLayouts(count int) []string {
	r := rand.New(rand.NewPCG(7, 1))
	var out []string
	for range count {
		steps := [][]string{{"column", "", "after", "a"}, {"split", "a", "b", pick("vertical", "horizontal")(r), "0.5"}, {"column", "b", "before", "c"}, {"dock", "c", "horizontal", "after", "t1", "0.3"}}
		for range 3 + r.IntN(16) {
			steps = append(steps, aStep(r))
		}
		out = append(out, jsonOf(steps))
	}
	return out
}

var oddTrees = []string{
	"", "  ", "null", "{}", "[]", `{"type":"pane"}`, `{"type":"pane","pane_id":" "}`, `{"type":"tile","tile_id":"t"}`, `{"type":"box","pane_id":"a"}`,
	`{"type":"pane","pane_id":"a","children":[{"type":"pane","pane_id":"b"}]}`,
	`{"type":"split","split_id":"s","direction":"vertical","ratio":0.5,"children":[]}`,
	`{"type":"split","split_id":"s","direction":"vertical","ratio":0.5,"children":[{"type":"pane","pane_id":"a"}]}`,
	`{"type":"split","split_id":"s","direction":"vertical","ratio":0.5,"children":[{"type":"pane","pane_id":"a"},{"type":"pane","pane_id":"a"}]}`,
	`{"type":"split","split_id":"","direction":"vertical","ratio":0.5,"children":[{"type":"pane","pane_id":"a"},{"type":"pane","pane_id":"b"}]}`,
	`{"type":"split","split_id":"s","direction":"sideways","ratio":0.5,"children":[{"type":"pane","pane_id":"a"},{"type":"pane","pane_id":"b"}]}`,
	`{"type":"split","split_id":"s","direction":"vertical","ratio":1.5,"children":[{"type":"pane","pane_id":"a"},{"type":"pane","pane_id":"b"}]}`,
	`{"type":"split","split_id":"s","direction":"vertical","children":[{"type":"pane","pane_id":"a"},{"type":"pane","pane_id":"b"}]}`,
	`{"type":"split","split_id":"s","direction":"horizontal","ratio":0.2,"children":[{"type":"pane","pane_id":"a"},{"type":"pane","pane_id":"b"},{"type":"pane","pane_id":"c"}]}`,
	`{"type":"split","split_id":"s","direction":"vertical","ratio":0.2,"ratio_locked":true,"children":[{"type":"split","split_id":"s","direction":"horizontal","ratio":0.5,"children":[{"type":"pane","pane_id":"a"},{}]},{"type":"tile","tile_id":"b","tile_kind":"browser","tabs":[{"id":"1","url":"x"},{"id":"1","url":"y"}],"tab_shown":5}]}`,
	`{"type":"split","split_id":"s","direction":"vertical","ratio":0.2,"children":[{"type":"pane","pane_id":"a","window":{"x":1,"y":2,"width":0,"height":-4}},{"type":"pane","pane_id":"b","wanted_cols":-3,"accordion":true}]}`,
	`{"type":"split","split_id":"s","direction":null,"ratio":null,"children":null,"window":null,"tabs":null}`,
}

func askLayouts(ask asker) {
	ask("layouttree.steps", func(question string) string {
		l := layouts{splits: counting("s")}
		var out strings.Builder
		for _, step := range read[[][]string](question) {
			before := outlined(l.tree) + outlined(l.other)
			told, ok := l.take(step)
			after := outlined(l.tree) + outlined(l.other)
			if !ok && before != after {
				panic("a refused step changed the tree: " + strings.Join(step, " "))
			}
			fmt.Fprintf(&out, "%s %v%s %s\n", step[0], ok, told, outlined(l.tree))
		}
		stored, err := layouttree.EncodeLayout(l.tree)
		return out.String() + looked(l.tree, leafNames) + or(stored, err) + "\n" + outlined(l.other)
	}, madeUpLayouts(*madeUp/2)...)
	ask("layouttree.odd", func(question string) string {
		tree, err := layouttree.DecodeLayout(question)
		if err != nil {
			return "error"
		}
		return or("valid", layouttree.Validate(tree)) + "\n" + outlined(tree) + "\n" + outlined(layouttree.Rebalance(tree)) + fmt.Sprint("\n", layouttree.LeafIDs(tree), layouttree.LayoutEmpty(tree))
	}, oddTrees...)
	real, err := os.ReadFile("../layouttree/testdata/real_layouts.json")
	if err != nil {
		panic(err)
	}
	var stored []string
	for _, tree := range read[[]layouttree.Node](string(real)) {
		stored = append(stored, jsonOf(tree))
	}
	ask("layouttree.real", func(question string) string {
		tree, err := layouttree.DecodeLayout(question)
		names := layouttree.LeafIDs(tree)
		again, _ := layouttree.EncodeLayout(layouttree.Rebalance(tree))
		var out strings.Builder
		fmt.Fprintf(&out, "%v\n%s\n", err == nil, again)
		if len(names) > 0 {
			fmt.Fprintln(&out, looked(tree, names))
		}
		for _, name := range names {
			next, ok := layouttree.Remove(tree, name)
			fmt.Fprintln(&out, ok, outlined(next))
		}
		return out.String()
	}, stored...)
	ask("layouttree.markdown_tile_id", func(question string) string { return layouttree.MarkdownTileID(two(question)) },
		"studio|/a/b.md", "|/a/b.md", "studio|/a/../a/b.md", "studio|a//b.md", "Studio | /é.md ", "|", "studio|")
}

type desktopAsked struct {
	Desktop  profiles.Desktop
	Previous layouttree.Node
	Focus    string
}

func aDesktop(r *rand.Rand) desktopAsked {
	tree := aTree(r, leafNames[:2+r.IntN(5)]...)
	previous := tree
	if r.IntN(2) == 0 {
		tree, _ = layouttree.Remove(tree, leafNames[r.IntN(2)])
	}
	if r.IntN(4) == 0 {
		tree, _ = layouttree.PopOut(tree, "c", layouttree.TileWindow{X: 1})
	}
	if tree.Type == "" {
		tree = previous
	}
	desktop := profiles.Desktop{ID: "p1/desktop_1", ProfileID: "p1", Name: "One", Tree: tree, ShortcutSlot: pick(0, 1, 9, 10, -1)(r), ActivePaneID: pick(append([]string{""}, leafNames...)...)(r), FocusHistory: some(r, 5, leafNames...)}
	for _, id := range layouttree.PaneIDs(tree) {
		if r.IntN(12) != 0 {
			desktop.Panes = append(desktop.Panes, profiles.Pane{PaneID: id, DesktopID: desktop.ID, Kind: pick(profiles.PaneKindAgent, profiles.PaneKindAgent, profiles.PaneKindAgent, profiles.PaneKindAgent, profiles.PaneKindChat, "shell")(r), SessionID: protocol.SessionID(pick("s-"+id, "s-"+id, "s-"+id, "s-"+id, "")(r)), RuntimeID: protocol.TerminalID(pick("t-"+id, "t-"+id, "t-"+id, "t-"+id, "")(r)), Status: pick(profiles.PaneStatusReady, profiles.PaneStatusSpawning, profiles.PaneStatusReady, profiles.PaneStatusReady, "gone")(r)})
		}
	}
	if len(desktop.Panes) > 0 && r.IntN(10) == 0 {
		desktop.Panes = append(desktop.Panes, desktop.Panes[0])
	}
	return desktopAsked{Desktop: desktop, Previous: previous, Focus: pick(leafNames...)(r)}
}

func refused(err error) string {
	return fmt.Sprintf("%s %v %v", profiles.CodeOf(err), profiles.IsNotFound(err), err)
}

type rosterAsked struct {
	Profile  profiles.Profile
	Desktops []profiles.Desktop
	Refs     []string
}

func askProfiles(ask asker) {
	r := rand.New(rand.NewPCG(7, 2))
	var desktops []string
	for range *madeUp / 3 {
		desktops = append(desktops, jsonOf(aDesktop(r)))
	}
	ask("profiles.desktop", func(question string) string {
		asked := read[desktopAsked](question)
		told := func(d profiles.Desktop) string {
			checked := "fine"
			if err := profiles.CheckDesktop(d); err != nil {
				checked = refused(err)
			}
			return fmt.Sprintf("%q %q %s %s\n", d.ActivePaneID, d.FocusHistory, outlined(d.Tree), checked)
		}
		return told(asked.Desktop) + told(profiles.Settle(asked.Desktop)) +
			told(profiles.SettleAfter(asked.Desktop, asked.Previous, profiles.RecentThenLeft)) +
			told(profiles.SettleAfter(asked.Desktop, asked.Previous, profiles.RecentThenPosition)) +
			told(profiles.Focus(asked.Desktop, asked.Focus)) + told(profiles.Focus(asked.Desktop, ""))
	}, desktops...)
	names := []string{"", "  ", " Work ", strings.Repeat("é", 80), strings.Repeat("é", 81), strings.Repeat("x", 300), "a\nb", "tab\there", "\x00"}
	ask("profiles.name", func(name string) string {
		kept, err := profiles.ValidateName("desktop", name)
		if err != nil {
			return refused(err)
		}
		return strconv.Quote(kept)
	}, names...)
	ask("profiles.slot", func(question string) string {
		slot := number(question)
		told := "fine"
		if err := profiles.ValidateShortcutSlot(slot); err != nil {
			told = refused(err)
		}
		return told + " " + profiles.NumberedDesktopID("p-1", slot)
	}, "0", "1", "9", "10", "-1")
	ids := []string{"", "p-1/desktop_1", "p-1/desktop_9", "p-1/desktop_0", "p-1/desktop_10", "p-1/desktop_01", "p-1/desktop_+1", "p-2/desktop_3", "p-1/p-2/desktop_1", "desktop_3", "3", " 3 ", "/desktop_4", "p-1/home", "x", "p-1/desktop_", "a/b/desktop_2", "home", "Desktop 3", "0", "10"}
	ask("profiles.desktop_id", func(id string) string {
		return fmt.Sprintf("%d %v %q", profiles.DesktopSlot(id), profiles.IsNumberedDesktopID("p-1", id), profiles.NumberedDesktopRef("p-1", id))
	}, ids...)
	ask("profiles.stale", func(string) string { return refused(profiles.Stale("desktop", "d-1", 3, 5)) }, "")
	home := func(slot int) string { return profiles.NumberedDesktopID("p-1", slot) }
	roster := []profiles.Desktop{
		{ID: profiles.HomeDesktopID("p-1"), ProfileID: "p-1", Kind: profiles.DesktopKindHome, Name: "Home"},
		{ID: home(1), ProfileID: "p-1", Kind: profiles.DesktopKindDesktop, ShortcutSlot: 1},
		{ID: home(2), ProfileID: "p-1", Kind: profiles.DesktopKindDesktop, ShortcutSlot: 2, Name: "Review"},
		{ID: "d-loose", ProfileID: "p-1", Kind: profiles.DesktopKindDesktop, Name: "review"},
		{ID: "d-named", ProfileID: "p-1", Kind: profiles.DesktopKindDesktop, Name: "Straße", Ephemeral: true},
		{ID: "d-blank", ProfileID: "p-1", Kind: profiles.DesktopKindDesktop},
		{ID: "d-digit", ProfileID: "p-1", Kind: profiles.DesktopKindDesktop, Name: "7"},
	}
	refs := append([]string{"Review", "review", " REVIEW ", "straße", "STRASSE", "d-loose", "d-blank", "current", "Current", "7", "2", "1", "desktop 1", "Home", "p-1/desktop_2", "p-2/desktop_2", "p-2/home", "missing", "d-", "Desktop 5"}, ids...)
	var rosters []string
	for i := range len(roster) + 1 {
		rosters = append(rosters, jsonOf(rosterAsked{Profile: profiles.Profile{ID: "p-1", Name: "Work", CurrentDesktopID: home(2)}, Desktops: roster[:i], Refs: refs}))
	}
	backwards := slices.Clone(roster)
	slices.Reverse(backwards)
	rosters = append(rosters, jsonOf(rosterAsked{Profile: profiles.Profile{ID: "p-1", Name: "Work"}, Desktops: backwards, Refs: refs}))
	ask("profiles.refs", func(question string) string {
		asked := read[rosterAsked](question)
		var out strings.Builder
		for _, desktop := range asked.Desktops {
			fmt.Fprintf(&out, "%q\n", profiles.DesktopLabel(desktop, asked.Desktops))
		}
		fmt.Fprintf(&out, "%s\n", profiles.DesktopDirectory(asked.Profile, asked.Desktops))
		for _, ref := range asked.Refs {
			found, err := profiles.ResolveDesktopRef(asked.Profile, asked.Desktops, ref)
			if err != nil {
				fmt.Fprintf(&out, "%q: %s\n", ref, refused(err))
				continue
			}
			fmt.Fprintf(&out, "%q: %s\n", ref, found.ID)
		}
		return out.String()
	}, rosters...)
	homeTree := profiles.HomeTree()
	homes := []string{jsonOf(homeTree), "{}"}
	for range 30 {
		tree := homeTree
		splits := counting("h")
		for range 1 + r.IntN(4) {
			leaves := append(layouttree.LeafIDs(tree), "")
			anchor := leaves[r.IntN(len(leaves))]
			if r.IntN(3) == 0 {
				if next, ok := layouttree.Remove(tree, anchor); ok {
					tree = next
				}
				continue
			}
			if next, ok := layouttree.DockTile(tree, anchor, pick(layouttree.DirectionVertical, layouttree.DirectionHorizontal)(r), r.IntN(2) == 0, splits(), fmt.Sprint("mine-", r.IntN(100)), pick("browser", "module")(r), pick("", `{"module":"x"}`)(r), "", 0.4); ok {
				tree = next
			}
		}
		homes = append(homes, jsonOf(tree))
	}
	ask("profiles.home", func(question string) string {
		tree := read[layouttree.Node](question)
		var out strings.Builder
		for _, tile := range layouttree.TileLeaves(tree) {
			fmt.Fprintln(&out, tile.TileID, profiles.HomeBuiltInTile(tile))
		}
		stored, err := layouttree.EncodeLayout(profiles.ResetHomeTree(tree, counting("n")))
		return out.String() + or(stored, err) + "\n" + profiles.HomeDesktopID("p-1")
	}, homes...)
	ask("profiles.built_in_tile", func(question string) string {
		return fmt.Sprint(profiles.HomeBuiltInTile(read[layouttree.TileLeaf](question)))
	}, builtInTiles(homeTree)...)
}

func builtInTiles(home layouttree.Node) []string {
	var out []string
	for _, tile := range layouttree.TileLeaves(home) {
		out = append(out, jsonOf(tile))
		changed := tile
		changed.TileID = "else"
		out = append(out, jsonOf(changed))
		for _, params := range []string{"", "x", "{}", "null", strings.ToUpper(tile.TileParams), strings.Replace(tile.TileParams, "}", `,"more":[1]}`, 1), " " + tile.TileParams + " ", tile.TileParams + "x"} {
			changed.TileParams = params
			out = append(out, jsonOf(changed))
		}
		changed = tile
		changed.TileKind = "browser"
		out = append(out, jsonOf(changed))
	}
	return out
}

type migrationAsked struct {
	Manifest profilemigration.Manifest
	Current  []profiles.Desktop
	Plan     profilemigration.Plan
	Launch   map[string]bool
}

func aMigration(r *rand.Rand) migrationAsked {
	var asked migrationAsked
	asked.Manifest.ProfileID = "p-1"
	pane := func(id string) profiles.Pane {
		return profiles.Pane{PaneID: id, Kind: profiles.PaneKindAgent, SessionID: protocol.SessionID("s-" + id), RuntimeID: protocol.TerminalID("t-" + id), Status: profiles.PaneStatusReady}
	}
	for i := range r.IntN(12) {
		ids := []string{fmt.Sprintf("g%d-a", i), fmt.Sprintf("g%d-b", i), fmt.Sprintf("g%d-c", i)}[:1+r.IntN(3)]
		tree := aTree(r, ids...)
		group := profilemigration.Group{ID: fmt.Sprint("g", i), Title: fmt.Sprint("Group ", i), Directory: "/w", DesktopID: fmt.Sprint("d-", i), LeafIDs: slices.Clone(ids)}
		if i < 9 && r.IntN(4) != 0 {
			group.ShortcutSlot = i + 1
		}
		desktop := profiles.Desktop{ID: group.DesktopID, ProfileID: "p-1", Name: group.Title, Kind: profiles.DesktopKindDesktop, ShortcutSlot: group.ShortcutSlot, OrderKey: fmt.Sprint("k", i), Tree: tree, ActivePaneID: ids[0], FocusHistory: []string{ids[0]}, Revision: int64(i)}
		for _, id := range ids {
			desktop.Panes = append(desktop.Panes, pane(id))
		}
		if r.IntN(3) == 0 {
			tile := fmt.Sprint("tile-", r.IntN(3))
			desktop.Tree, _ = layouttree.DockTile(desktop.Tree, ids[0], layouttree.DirectionHorizontal, false, fmt.Sprint("t-", i), tile, "markdown", "/a.md", "", 0.5)
			group.LeafIDs = append(group.LeafIDs, tile)
		}
		asked.Manifest.Groups = append(asked.Manifest.Groups, group)
		asked.Current = append(asked.Current, desktop)
	}
	asked.Plan = profilemigration.InitialPlan(asked.Manifest)
	for range r.IntN(5) {
		targets := asked.Plan.Desktops
		if len(targets) < 2 {
			break
		}
		from, to := &targets[r.IntN(len(targets))], &targets[r.IntN(len(targets))]
		if from == to || from.Tree == nil {
			continue
		}
		moved := from.Tree
		from.Tree = nil
		if to.Tree != nil {
			moved = &profilemigration.Node{Direction: pick(layouttree.DirectionVertical, layouttree.DirectionHorizontal)(r), Ratio: pick(0.3, 0.5, 0.7)(r), Children: []profilemigration.Node{*moved, *to.Tree}}
		}
		to.Tree = moved
	}
	for i := range r.IntN(4) {
		id := fmt.Sprint("launched-", i)
		if len(asked.Current) == 0 || r.IntN(3) == 0 {
			asked.Current = append(asked.Current, profiles.Desktop{ID: fmt.Sprint("d-new-", i), ProfileID: "p-1", Kind: profiles.DesktopKindDesktop, ShortcutSlot: pick(0, 9, 0)(r), Tree: layouttree.DefaultLayout(id), ActivePaneID: id, Panes: []profiles.Pane{pane(id)}})
			continue
		}
		at := r.IntN(len(asked.Current))
		desktop := &asked.Current[at]
		switch r.IntN(5) {
		case 0:
			leaf := layouttree.LeafIDs(desktop.Tree)
			if len(leaf) > 0 {
				desktop.Tree, _ = layouttree.Remove(desktop.Tree, leaf[0])
				desktop.Panes = slices.DeleteFunc(desktop.Panes, func(p profiles.Pane) bool { return p.PaneID == leaf[0] })
			}
		case 1:
			desktop.ShortcutSlot = pick(0, 0, 4)(r)
		case 2:
			asked.Current = slices.Delete(asked.Current, at, at+1)
		default:
			if panes := layouttree.PaneIDs(desktop.Tree); len(panes) > 0 {
				desktop.Tree, _ = layouttree.Split(desktop.Tree, panes[0], id, "l-"+id, layouttree.DirectionVertical, 0.5)
				desktop.Panes = append(desktop.Panes, pane(id))
			}
		}
	}
	if r.IntN(3) == 0 {
		asked.Launch = map[string]bool{fmt.Sprint("d-", r.IntN(4)): true}
	}
	return asked
}

func askMigration(ask asker) {
	r := rand.New(rand.NewPCG(7, 3))
	var questions []string
	for range *madeUp / 6 {
		questions = append(questions, jsonOf(aMigration(r)))
	}
	ask("profilemigration.plan", func(question string) string {
		asked := read[migrationAsked](question)
		var out strings.Builder
		live := profilemigration.LiveGroups(asked.Manifest, asked.Current)
		for _, group := range live {
			var panes []string
			for _, pane := range group.Panes {
				panes = append(panes, pane.PaneID)
			}
			fmt.Fprintln(&out, group.ID, group.LeafCount(), panes, outlined(group.Tree))
		}
		told := func(name string, plan profilemigration.Plan) {
			text, err := profilemigration.EncodePlan(plan)
			fmt.Fprintf(&out, "%s %s\n", name, or(text, err))
			if err := plan.Check(live); err != nil {
				fmt.Fprintln(&out, refused(err))
			}
			outcome, err := profilemigration.Materialize(plan, live, asked.Current, asked.Launch, counting("m"))
			if err != nil {
				fmt.Fprintln(&out, refused(err))
				return
			}
			fmt.Fprintln(&out, "deleted", outcome.Deleted)
			for _, d := range outcome.Desktops {
				var panes []string
				for _, pane := range d.Panes {
					panes = append(panes, pane.PaneID+"@"+pane.DesktopID)
				}
				fmt.Fprintf(&out, "%q %q %q %s %d %q %q %q %d %v %s\n", d.ID, d.ProfileID, d.Name, d.Kind, d.ShortcutSlot, d.OrderKey, d.ActivePaneID, d.FocusHistory, d.Revision, panes, outlined(d.Tree))
			}
		}
		told("asked", asked.Plan)
		told("initial", profilemigration.InitialPlan(asked.Manifest))
		told("retired", asked.Plan.Retire(live))
		told("reconciled", asked.Plan.Reconcile(asked.Current))
		told("both", asked.Plan.Reconcile(asked.Current).Retire(live))
		return out.String()
	}, questions...)
	ask("profilemigration.stored", func(raw string) string {
		manifest, manifestErr := profilemigration.DecodeManifest(raw)
		plan, planErr := profilemigration.DecodePlan(raw)
		if manifestErr != nil || planErr != nil {
			return fmt.Sprint(manifestErr != nil, planErr != nil)
		}
		manifestAgain, err := profilemigration.EncodeManifest(manifest)
		planAgain, planErr := profilemigration.EncodePlan(plan)
		return or(manifestAgain, err) + or(planAgain, planErr)
	}, "", "{}", "null", "[]", "{", `{"profile_id":"p","groups":[{"id":"g","leaf_ids":["a"],"shortcut_slot":3}],"dropped_workspaces":[{"workspace_id":"w","title":"<T>","reason":"empty"}],"dropped_placements":[{"session_id":"s","kept_pane_id":"k"}],"dropped_panes":[{"pane_id":"p","session_id":"s"}],"renamed_panes":[{"from":"a","to":"b"}],"unplaced_sessions":["s"],"desktops":[{"key":"k","desktop_id":"d","shortcut_slot":2,"tree":{"direction":"vertical","ratio":0.1,"children":[{"group":"a"},{"group":"b"}]}}]}`,
		`{"groups":[],"desktops":[{"key":"k","tree":null}],"dropped_panes":[]}`)
}
