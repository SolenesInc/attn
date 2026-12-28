package layouttree

import (
	"encoding/json"
	"slices"
	"strings"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	DefaultSplitRatio = 0.5
)

type Direction string

const (
	DirectionVertical   Direction = "vertical"
	DirectionHorizontal Direction = "horizontal"
)

type RatioMode string

const (
	RatioModeAutomatic RatioMode = "automatic"
)

type TileKind string

const (
	TileKindBrowser TileKind = "browser"
	TileKindModule  TileKind = "module"
	TileKindSurface TileKind = "surface"
)

type ColumnTraits struct {
	WantedCols     int  `json:"wanted_cols,omitempty"`
	WantedAreaCols int  `json:"wanted_area_cols,omitempty"`
	Accordion      bool `json:"accordion,omitempty"`
}

type Node struct {
	Type          string             `json:"type"`
	PaneID        string             `json:"pane_id,omitempty"`
	TileID        string             `json:"tile_id,omitempty"`
	TileKind      string             `json:"tile_kind,omitempty"`
	TileParams    string             `json:"tile_params,omitempty"`
	TileSessionID protocol.SessionID `json:"tile_session_id,omitempty"`
	ShowRequests  int                `json:"show_requests,omitempty"`
	Tabs          []Tab              `json:"tabs,omitempty"`
	TabShown      int                `json:"tab_shown,omitempty"`
	ColumnTraits
	Window      *TileWindow `json:"window,omitempty"`
	SplitID     string      `json:"split_id,omitempty"`
	Direction   Direction   `json:"direction,omitempty"`
	Ratio       float64     `json:"ratio,omitempty"`
	RatioLocked bool        `json:"ratio_locked,omitempty"`
	RatioMode   RatioMode   `json:"ratio_mode,omitempty"`
	Children    []Node      `json:"children,omitempty"`
}

type Tab struct {
	ID     string `json:"id"`
	URL    string `json:"url"`
	Title  string `json:"title,omitempty"`
	Name   string `json:"name,omitempty"`
	Pinned bool   `json:"pinned,omitempty"`
}

type TileWindow struct {
	X      float64 `json:"x"`
	Y      float64 `json:"y"`
	Width  float64 `json:"width"`
	Height float64 `json:"height"`
}

func EncodeLayout(node Node) (string, error) {
	data, err := json.Marshal(node)
	if err != nil {
		return "", err
	}
	return string(data), nil
}

func DecodeLayout(layoutJSON string) (Node, error) {
	if strings.TrimSpace(layoutJSON) == "" {
		return Node{}, nil
	}
	var node Node
	if err := json.Unmarshal([]byte(layoutJSON), &node); err != nil {
		return Node{}, err
	}
	return node, nil
}

func Rebalance(node Node) Node {
	if node.Type != "split" || len(node.Children) < 2 {
		return node
	}

	firstChild := Rebalance(node.Children[0])
	secondChild := Rebalance(node.Children[1])
	node.Children = []Node{firstChild, secondChild}

	if node.RatioLocked {
		return node
	}

	firstSpan := splitChainSpanCount(firstChild, node.Direction)
	secondSpan := splitChainSpanCount(secondChild, node.Direction)
	if totalSpan := firstSpan + secondSpan; totalSpan > 0 {
		node.Ratio = float64(firstSpan) / float64(totalSpan)
	}
	return node
}

func splitChainSpanCount(node Node, direction Direction) int {
	if node.Type != "split" || node.Direction != direction || len(node.Children) < 2 {
		return 1
	}
	return splitChainSpanCount(node.Children[0], direction) + splitChainSpanCount(node.Children[1], direction)
}

func leafIDOf(node Node) string {
	switch node.Type {
	case "pane":
		return node.PaneID
	case "tile":
		return node.TileID
	}
	return ""
}

func isLeaf(node Node) bool {
	return node.Type == "pane" || node.Type == "tile"
}

func walk(node Node, visit func(Node)) {
	visit(node)
	if node.Type != "split" {
		return
	}
	for _, child := range node.Children {
		walk(child, visit)
	}
}

func findNode(node Node, match func(Node) bool) (Node, bool) {
	if match(node) {
		return node, true
	}
	if node.Type != "split" {
		return Node{}, false
	}
	for _, child := range node.Children {
		if found, ok := findNode(child, match); ok {
			return found, true
		}
	}
	return Node{}, false
}

func rewriteFirst(node Node, rewrite func(Node) (Node, bool)) (Node, bool) {
	if next, ok := rewrite(node); ok {
		return next, true
	}
	if node.Type != "split" {
		return node, false
	}
	for i, child := range node.Children {
		next, ok := rewriteFirst(child, rewrite)
		if !ok {
			continue
		}
		children := slices.Clone(node.Children)
		children[i] = next
		node.Children = children
		return node, true
	}
	return node, false
}

func isPane(paneID string) func(Node) bool {
	return func(node Node) bool { return node.Type == "pane" && node.PaneID == paneID }
}

func isTile(tileID string) func(Node) bool {
	return func(node Node) bool { return node.Type == "tile" && node.TileID == tileID }
}

func isLeafWithID(id string) func(Node) bool {
	return func(node Node) bool { return isLeaf(node) && leafIDOf(node) == id }
}

func collapsed(children []Node) (Node, bool) {
	if len(children) == 0 {
		return Node{}, true
	}
	return children[0], false
}

func Remove(node Node, leafID string) (Node, bool) {
	traits := ColumnTraitsOf(node, leafID)
	var stayers []string
	if at, ok := ColumnOf(node, leafID); ok {
		stayers = slices.DeleteFunc(LeafIDs(Columns(node)[at]), func(id string) bool { return id == leafID })
	}
	next, removed, empty := removeNode(node, leafID)
	if !removed {
		return node, false
	}
	if empty {
		return Node{}, true
	}
	if len(stayers) == 0 {
		return next, true
	}
	next, _ = SetColumnTraits(next, stayers[0], traits)
	return next, true
}

func removeNode(node Node, id string) (Node, bool, bool) {
	if isLeaf(node) {
		if leafIDOf(node) == id {
			return Node{}, true, true
		}
		return node, false, false
	}
	if node.Type != "split" {
		return Node{}, false, true
	}
	children := make([]Node, 0, 2)
	removed := false
	for _, child := range node.Children {
		next, childRemoved, empty := removeNode(child, id)
		removed = removed || childRemoved
		if !empty {
			children = append(children, next)
		}
	}
	if len(children) < 2 {
		survivor, empty := collapsed(children)
		return survivor, removed, empty
	}
	node.Children = children[:2]
	return node, removed, false
}

func HasPane(node Node, paneID string) bool {
	_, found := findNode(node, isPane(paneID))
	return found
}

func PaneIDs(node Node) []string {
	var ids []string
	walk(node, func(visited Node) {
		if visited.Type == "pane" {
			ids = append(ids, visited.PaneID)
		}
	})
	return ids
}

func HasTile(node Node, tileID string) bool {
	_, found := findNode(node, isTile(tileID))
	return found
}

func TileIDs(node Node) []string {
	var ids []string
	walk(node, func(visited Node) {
		if visited.Type == "tile" {
			ids = append(ids, visited.TileID)
		}
	})
	return ids
}

func HasLeaf(node Node, leafID string) bool {
	return HasPane(node, leafID) || HasTile(node, leafID)
}

func LeafIDs(node Node) []string {
	var ids []string
	walk(node, func(visited Node) {
		if isLeaf(visited) {
			ids = append(ids, leafIDOf(visited))
		}
	})
	return ids
}

func LayoutEmpty(node Node) bool {
	return len(PaneIDs(node)) == 0 && len(TileIDs(node)) == 0
}

func findLeaf(node Node, id string) (Node, bool) {
	return findNode(node, isLeafWithID(id))
}

func updateTile(node Node, tileID string, update func(*Node)) (Node, bool) {
	target := isTile(tileID)
	return rewriteFirst(node, func(candidate Node) (Node, bool) {
		if !target(candidate) {
			return candidate, false
		}
		update(&candidate)
		return candidate, true
	})
}

func MainLeafIDs(node Node) []string {
	var ids []string
	walk(node, func(visited Node) {
		if isLeaf(visited) && visited.Window == nil {
			ids = append(ids, leafIDOf(visited))
		}
	})
	return ids
}

func ReplaceTile(node Node, tileID string, by TileLeaf) (Node, bool) {
	return updateTile(node, tileID, func(tile *Node) {
		tile.TileID, tile.TileKind, tile.TileSessionID = by.TileID, by.TileKind, by.TileSessionID
		setTileParams(tile, by.TileParams)
	})
}

func setTileParams(tile *Node, tileParams string) {
	tile.TileParams = strings.TrimSpace(tileParams)
	if tile.TileParams == "" {
		tile.Tabs, tile.TabShown = nil, 0
		return
	}
	if tile.TabShown >= 0 && tile.TabShown < len(tile.Tabs) {
		tile.Tabs = slices.Clone(tile.Tabs)
		if shown := tile.Tabs[tile.TabShown]; shown.Pinned && shown.URL != tile.TileParams {
			showUnpinnedTab(tile)
		}
		tile.Tabs[tile.TabShown].URL = tile.TileParams
	}
}

func showUnpinnedTab(tile *Node) {
	tile.TabShown = slices.IndexFunc(tile.Tabs, func(tab Tab) bool { return !tab.Pinned })
	if tile.TabShown < 0 {
		tile.TabShown = len(tile.Tabs)
		tile.Tabs = append(tile.Tabs, Tab{ID: uuid.NewString()})
	}
}

type TileLeaf struct {
	TileID        string
	TileKind      string
	TileParams    string
	TileSessionID protocol.SessionID
}

func TileLeaves(node Node) []TileLeaf {
	var leaves []TileLeaf
	walk(node, func(visited Node) {
		if visited.Type != "tile" {
			return
		}
		leaves = append(leaves, TileLeaf{
			TileID:        visited.TileID,
			TileKind:      visited.TileKind,
			TileParams:    visited.TileParams,
			TileSessionID: visited.TileSessionID,
		})
	})
	return leaves
}

type ValidationError struct {
	Path   string
	Reason string
}

func (e *ValidationError) Error() string {
	return "layout tree invalid at " + e.Path + ": " + e.Reason
}

func Validate(node Node) error {
	if LayoutEmpty(node) && node.Type == "" && len(node.Tabs) == 0 && node.TabShown == 0 {
		return nil
	}
	seen := make(map[string]string)
	return validateNode(node, "root", seen)
}

func claimNodeID(seen map[string]string, path, id, what string) error {
	if strings.TrimSpace(id) == "" || strings.TrimSpace(id) != id {
		return &ValidationError{Path: path, Reason: what + " id is empty or padded"}
	}
	if previous, ok := seen[id]; ok {
		return &ValidationError{Path: path, Reason: what + " id " + id + " is already used at " + previous}
	}
	seen[id] = path
	return nil
}

func validateSplit(node Node, path string, seen map[string]string) error {
	if err := validateNoTabs(node, path, "split "+node.SplitID); err != nil {
		return err
	}
	if node.Window != nil {
		return &ValidationError{Path: path, Reason: "split " + node.SplitID + " has a window; only a pane or tile can pop out"}
	}
	if err := claimNodeID(seen, path, node.SplitID, "split"); err != nil {
		return err
	}
	if node.Direction != DirectionVertical && node.Direction != DirectionHorizontal {
		return &ValidationError{Path: path, Reason: "split " + node.SplitID + " has direction " + string(node.Direction)}
	}
	if !(node.Ratio > 0 && node.Ratio < 1) {
		return &ValidationError{Path: path, Reason: "split " + node.SplitID + " has a ratio outside (0,1)"}
	}
	if len(node.Children) != 2 {
		return &ValidationError{Path: path, Reason: "split " + node.SplitID + " does not have exactly two children"}
	}
	for i, child := range node.Children {
		if err := validateNode(child, path+"/"+node.SplitID+"["+string(rune('0'+i))+"]", seen); err != nil {
			return err
		}
	}
	return nil
}

func validateNoTabs(node Node, path, what string) error {
	if len(node.Tabs) > 0 || node.TabShown != 0 {
		return &ValidationError{Path: path, Reason: what + " has tabs; only a browser tile has tabs"}
	}
	return nil
}

func validateBrowserTabs(node Node, path string) error {
	if len(node.Tabs) == 0 {
		if node.TabShown != 0 {
			return &ValidationError{Path: path, Reason: "browser tile " + node.TileID + " has tab_shown without tabs"}
		}
		return nil
	}
	if len(node.Tabs) == 1 && !node.Tabs[0].Pinned {
		return &ValidationError{Path: path, Reason: "browser tile " + node.TileID + " has one unpinned tab; such a browser tile omits tabs"}
	}
	if node.TabShown < 0 || node.TabShown >= len(node.Tabs) {
		return &ValidationError{Path: path, Reason: "browser tile " + node.TileID + " has tab_shown outside tabs"}
	}
	seenIDs := make(map[string]bool, len(node.Tabs))
	for _, tab := range node.Tabs {
		if strings.TrimSpace(tab.ID) == "" || strings.TrimSpace(tab.ID) != tab.ID {
			return &ValidationError{Path: path, Reason: "browser tile " + node.TileID + " has an empty or padded tab id"}
		}
		if seenIDs[tab.ID] {
			return &ValidationError{Path: path, Reason: "browser tile " + node.TileID + " uses duplicate tab id " + tab.ID}
		}
		seenIDs[tab.ID] = true
		if strings.TrimSpace(tab.URL) == "" {
			return &ValidationError{Path: path, Reason: "browser tile " + node.TileID + " has a tab without a url"}
		}
	}
	if node.Tabs[node.TabShown].URL != node.TileParams {
		return &ValidationError{Path: path, Reason: "browser tile " + node.TileID + " shown tab url does not match tile_params"}
	}
	return nil
}

func validateNode(node Node, path string, seen map[string]string) error {
	switch node.Type {
	case "pane":
		if err := validateNoTabs(node, path, "pane "+node.PaneID); err != nil {
			return err
		}
		return claimNodeID(seen, path, node.PaneID, "pane")
	case "tile":
		if strings.TrimSpace(node.TileKind) == "" {
			return &ValidationError{Path: path, Reason: "tile " + node.TileID + " has no kind"}
		}
		if err := claimNodeID(seen, path, node.TileID, "tile"); err != nil {
			return err
		}
		if node.TileKind == string(TileKindBrowser) {
			return validateBrowserTabs(node, path)
		}
		return validateNoTabs(node, path, "tile "+node.TileID)
	case "split":
		return validateSplit(node, path, seen)
	default:
		return &ValidationError{Path: path, Reason: "unknown node type " + node.Type}
	}
}
